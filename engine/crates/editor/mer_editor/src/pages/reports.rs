//! Reports: every problem the project knows about, verification results with their nightly
//! trend against the gates, and the replays and captures that go with them.
//!
//! Everything here is read from files: task checks, the settings and people files, and what
//! sits under each `verify/` folder (gate definitions in `gates/`, nightly reports named by
//! date, scenario results, goldens) plus `.mrec` replays and `.mnetcap` captures. Nothing is
//! measured here, and `mer_verify` does not write these reports yet, so a project shows only
//! what its own tools have written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime};

use egui::{pos2, vec2, Align, Align2, Frame, Layout, Margin, Rect, Sense, Ui};
use mer_agents::{CheckOutcome, TaskKind, TaskMeta};

use crate::icons::Icon;
use crate::pages::engine;
use crate::project::Project;
use crate::shell::{self, Planned};
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// The verification spec, which owns gates, reports and goldens.
const VERIFY_SPEC: &str = "docs/game-engine/modules/ai-tooling/verification.md";

/// Problems listed before "Show all".
const PROBLEM_ROWS: usize = 14;

#[derive(Default)]
pub struct State {
    scan: Option<Scan>,
    pending: Option<Receiver<Scan>>,
    scanned: Option<Instant>,
    /// Problems from the scan, tasks and files, and the generation they were worked out at.
    problems: Vec<Problem>,
    problems_at: Option<(u64, u64)>,
    scans: u64,
    source: Option<Source>,
    show_all: bool,
}

/// Where a problem comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Check,
    Report,
    Settings,
    People,
}

impl Source {
    const ALL: [Source; 4] = [
        Source::Check,
        Source::Report,
        Source::Settings,
        Source::People,
    ];

    fn label(self) -> &'static str {
        match self {
            Source::Check => "Task checks",
            Source::Report => "Reports",
            Source::Settings => "Settings",
            Source::People => "People",
        }
    }
}

/// How bad a problem is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Fail,
    Pending,
}

/// Where a problem points.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Task(u64),
    /// A file relative to the project root.
    File(String),
    Setting(String),
    Page(Page),
}

/// Something that needs a person or an agent.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub source: Source,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub link: Link,
    /// Identifies the problem across scans; a task filed for it carries it in its origin.
    pub key: String,
    /// What a task for it should carry.
    pub attachments: Vec<String>,
    pub spec_refs: Vec<String>,
}

impl Problem {
    /// The origin a task filed from here records.
    pub fn origin(&self) -> String {
        format!("Reports: {}", self.key)
    }
}

/// A gate definition from `verify/gates/*.ron`.
#[derive(Clone, Debug, PartialEq)]
pub struct Gate {
    pub id: String,
    pub kind: String,
    pub trigger: String,
    pub thresholds: Vec<(String, Value)>,
    pub path: String,
}

/// A number or a yes/no from a report or a gate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Flag(bool),
}

impl Value {
    fn show(self) -> String {
        match self {
            Value::Number(n) if n.fract() == 0.0 && n.abs() < 1e12 => format!("{n:.0}"),
            Value::Number(n) => format!("{n}"),
            Value::Flag(flag) => if flag { "yes" } else { "no" }.into(),
        }
    }
}

/// A value that missed its threshold.
#[derive(Clone, Debug, PartialEq)]
pub struct Miss {
    pub field: String,
    pub value: Value,
    /// The threshold and the gate it came from; `None` for a yes/no result that is no.
    pub limit: Option<(Value, bool, String)>,
}

impl Miss {
    pub fn describe(&self) -> String {
        match &self.limit {
            Some((Value::Number(limit), minimum, gate)) => format!(
                "{} {} is {} the {gate} limit of {}",
                self.field,
                self.value.show(),
                if *minimum { "under" } else { "over" },
                Value::Number(*limit).show()
            ),
            Some((limit, _, gate)) => format!(
                "{} is {}, {gate} needs {}",
                self.field,
                self.value.show(),
                limit.show()
            ),
            None => format!("{} is no", self.field),
        }
    }
}

/// One report file: its fields and what missed.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The file stem: a date for nightly reports.
    pub name: String,
    pub path: String,
    pub values: Vec<(String, Value)>,
    pub misses: Vec<Miss>,
}

/// Reports in one folder under a `verify/` folder: `soak`, `hitreg`.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    /// The game folder, or empty for the project's own `verify/`.
    pub game: String,
    pub dir: String,
    /// True when the files are named by date, one per night.
    pub nightly: bool,
    /// Oldest first.
    pub reports: Vec<Report>,
    /// Ids of the gates whose thresholds apply.
    pub gates: Vec<String>,
}

impl Series {
    /// Passing reports in a row, from the newest back.
    pub fn streak(&self) -> usize {
        self.reports
            .iter()
            .rev()
            .take_while(|report| report.misses.is_empty())
            .count()
    }
}

/// A replay or a capture file.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: String,
    pub game: String,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    /// What the file says about itself.
    pub facts: String,
    pub capture: bool,
}

/// Golden files in one folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Goldens {
    pub dir: String,
    pub approved: usize,
    pub proposed: usize,
}

/// What the background scan found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    pub gates: Vec<Gate>,
    pub series: Vec<Series>,
    pub recordings: Vec<Recording>,
    pub goldens: Vec<Goldens>,
    /// Files under `verify/` that would not read, with why.
    pub unreadable: Vec<(String, String)>,
    /// Green nights each phase plan asks for, by game: `(nights, plan path)`.
    pub targets: BTreeMap<String, (usize, String)>,
}

/// The value of `field` when it is written as a bare name, such as `kind: NetSoak`. RON reads
/// those as units, so the text is searched for them.
fn ident_field(text: &str, field: &str) -> Option<String> {
    let mut rest = text;
    while let Some(at) = rest.find(field) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + field.len()..].trim_start();
        rest = &rest[at + field.len()..];
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let Some(value) = after.strip_prefix(':') else {
            continue;
        };
        let value = value.trim_start().trim_start_matches('"');
        let name: String = value
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '-')
            .collect();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn to_value(value: &ron::Value) -> Option<Value> {
    match value {
        ron::Value::Bool(flag) => Some(Value::Flag(*flag)),
        ron::Value::Number(number) => Some(Value::Number(number.into_f64())),
        ron::Value::Option(Some(inner)) => to_value(inner),
        _ => None,
    }
}

/// The top-level fields of a RON struct: numbers and yes/no values only.
fn fields(value: &ron::Value) -> Vec<(String, Value)> {
    let ron::Value::Map(map) = value else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(key, value)| match key {
            ron::Value::String(key) => Some((key.clone(), to_value(value)?)),
            _ => None,
        })
        .collect()
}

fn string_field(value: &ron::Value, name: &str) -> Option<String> {
    let ron::Value::Map(map) = value else {
        return None;
    };
    map.iter().find_map(|(key, value)| match (key, value) {
        (ron::Value::String(key), ron::Value::String(text)) if key == name => Some(text.clone()),
        _ => None,
    })
}

fn sub_map<'a>(value: &'a ron::Value, name: &str) -> Option<&'a ron::Value> {
    let ron::Value::Map(map) = value else {
        return None;
    };
    map.iter().find_map(|(key, value)| match key {
        ron::Value::String(key) if key == name => Some(value),
        _ => None,
    })
}

/// Reads a gate definition.
pub fn parse_gate(text: &str, path: &str) -> Result<Gate, String> {
    let value: ron::Value = ron::from_str(text).map_err(|err| err.to_string())?;
    let stem = Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Gate {
        id: string_field(&value, "id").unwrap_or(stem),
        kind: string_field(&value, "kind")
            .or_else(|| ident_field(text, "kind"))
            .unwrap_or_default(),
        trigger: string_field(&value, "trigger")
            .or_else(|| ident_field(text, "trigger"))
            .unwrap_or_default(),
        thresholds: sub_map(&value, "thresholds")
            .map(fields)
            .unwrap_or_default(),
        path: path.to_string(),
    })
}

/// True when a threshold is a floor (hit agreement, completion, coverage) rather than a
/// ceiling (tick time, bandwidth).
fn is_floor(key: &str) -> bool {
    ["agreement", "completion", "coverage", "success"]
        .iter()
        .any(|word| key.contains(word))
}

/// The threshold for `field`: the same name, or the name with a suffix such as `_p99` or
/// `_avg` on the report side.
fn threshold_for<'a>(field: &str, gates: &'a [&Gate]) -> Option<(&'a Value, &'a str, &'a str)> {
    gates.iter().find_map(|gate| {
        gate.thresholds.iter().find_map(|(key, limit)| {
            (field == key || field.starts_with(&format!("{key}_"))).then_some((
                limit,
                key.as_str(),
                gate.id.as_str(),
            ))
        })
    })
}

/// What in `values` misses the gates: a number past its threshold, or a yes/no that is no.
pub fn misses(values: &[(String, Value)], gates: &[&Gate]) -> Vec<Miss> {
    let mut misses = Vec::new();
    for (field, value) in values {
        match (value, threshold_for(field, gates)) {
            (Value::Number(n), Some((Value::Number(limit), key, gate))) => {
                let floor = is_floor(key);
                if (floor && n < limit) || (!floor && n > limit) {
                    misses.push(Miss {
                        field: field.clone(),
                        value: *value,
                        limit: Some((Value::Number(*limit), floor, gate.to_string())),
                    });
                }
            }
            (Value::Flag(flag), Some((Value::Flag(want), _, gate))) if flag != want => {
                misses.push(Miss {
                    field: field.clone(),
                    value: *value,
                    limit: Some((Value::Flag(*want), false, gate.to_string())),
                });
            }
            (Value::Flag(false), None) => misses.push(Miss {
                field: field.clone(),
                value: *value,
                limit: None,
            }),
            _ => {}
        }
    }
    misses
}

/// `2026-10-09` and the like.
fn is_date(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

/// True when the gate's id or file names `folder`: `net.soak.16` for `soak`.
fn gate_names(gate: &Gate, folder: &str) -> bool {
    let stem = Path::new(&gate.path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{} {stem}", gate.id)
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == folder)
}

/// "Stay green for 10 nights" in a phase plan gives 10.
pub fn green_nights(plan: &str) -> Option<usize> {
    let lower = plan.to_lowercase();
    let at = lower.find("green for ")?;
    let rest = &lower[at + "green for ".len()..];
    let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let after = rest[number.len()..].trim_start();
    (after.starts_with("night"))
        .then(|| number.parse().ok())
        .flatten()
}

/// What an `.mrec` header says: `MREC`, version (u16), input schema hash, seed, start tick
/// (u64 each) and players (u8), little-endian, per the input spec.
pub fn mrec_facts(bytes: &[u8]) -> String {
    if bytes.len() < 31 || &bytes[..4] != b"MREC" {
        return "Not an input recording: the MREC header is missing".into();
    }
    let u64_at = |at: usize| {
        let mut word = [0u8; 8];
        word.copy_from_slice(&bytes[at..at + 8]);
        u64::from_le_bytes(word)
    };
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    let seed = u64_at(14);
    let start = u64_at(22);
    let players = bytes[30];
    format!(
        "Input recording v{version} · {players} {} · seed {seed} · from tick {start}",
        if players == 1 { "player" } else { "players" }
    )
}

/// Reads every `verify/` folder and the replays and captures under each game. Runs on a
/// background thread.
pub fn scan(root: &Path, games: &[String]) -> Scan {
    let mut scan = Scan::default();
    let mut roots: Vec<(String, PathBuf)> = vec![
        (String::new(), root.join("verify")),
        (String::new(), root.join("engine/verify")),
    ];
    roots.extend(games.iter().map(|game| {
        (
            game.clone(),
            root.join("engine/games").join(game).join("verify"),
        )
    }));
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };

    // Gates first: every report folder needs them.
    let mut gates_of: Vec<(String, Vec<usize>)> = Vec::new();
    for (game, dir) in &roots {
        let mut mine = Vec::new();
        for path in ron_files(&dir.join("gates")) {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            match parse_gate(&text, &relative(&path)) {
                Ok(gate) => {
                    mine.push(scan.gates.len());
                    scan.gates.push(gate);
                }
                Err(err) => scan.unreadable.push((relative(&path), err)),
            }
        }
        gates_of.push((game.clone(), mine));
    }

    let phases = engine::roadmap(root);
    for (game, dir) in &roots {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        folders.sort();
        // A game's reports answer to its own gates and to the project-wide ones.
        let usable: Vec<&Gate> = gates_of
            .iter()
            .filter(|(owner, _)| owner.is_empty() || owner == game)
            .flat_map(|(_, ids)| ids.iter().map(|id| &scan.gates[*id]))
            .collect();
        for folder in folders {
            let name = folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            match name.as_str() {
                "gates" | "captures" | "scenarios" | "bots" | "baselines" => continue,
                "goldens" => {
                    scan.goldens.extend(goldens(&folder, &relative));
                    continue;
                }
                _ => {}
            }
            let gates: Vec<&Gate> = usable
                .iter()
                .copied()
                .filter(|gate| gate_names(gate, &name))
                .collect();
            let mut reports = Vec::new();
            for path in ron_files(&folder) {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let value: ron::Value = match ron::from_str(&text) {
                    Ok(value) => value,
                    Err(err) => {
                        scan.unreadable.push((relative(&path), err.to_string()));
                        continue;
                    }
                };
                let values = fields(&value);
                if values.is_empty() {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let night = string_field(&value, "night").filter(|night| is_date(night));
                reports.push(Report {
                    misses: misses(&values, &gates),
                    name: night.unwrap_or(stem),
                    path: relative(&path),
                    values,
                });
            }
            if reports.is_empty() {
                continue;
            }
            reports.sort_by(|a, b| a.name.cmp(&b.name));
            let nightly = reports.iter().all(|report| is_date(&report.name));
            scan.series.push(Series {
                name,
                game: game.clone(),
                dir: relative(&folder),
                nightly,
                reports,
                gates: gates.iter().map(|gate| gate.id.clone()).collect(),
            });
        }
        if !game.is_empty() && !scan.targets.contains_key(game) {
            if let Some(phase) = engine::phase_of(&phases, game) {
                let text = std::fs::read_to_string(root.join(&phase.path)).unwrap_or_default();
                if let Some(nights) = green_nights(&text) {
                    scan.targets
                        .insert(game.clone(), (nights, phase.path.clone()));
                }
            }
        }
    }

    for game in games {
        recordings(
            &root.join("engine/games").join(game),
            game,
            &relative,
            &mut scan.recordings,
        );
    }
    scan.recordings
        .sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    scan
}

fn ron_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("ron"))
        .collect();
    files.sort();
    files
}

/// Images under each folder of `goldens/`, with those under a `proposed` folder counted apart.
fn goldens(dir: &Path, relative: &dyn Fn(&Path) -> String) -> Vec<Goldens> {
    fn count(dir: &Path, proposed: bool, tally: &mut (usize, usize)) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                let inside = proposed || entry.file_name() == "proposed";
                count(&path, inside, tally);
            } else if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("png" | "exr" | "wav")
            ) {
                if proposed {
                    tally.1 += 1;
                } else {
                    tally.0 += 1;
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut loose = (0, 0);
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    for path in folders {
        if path.is_dir() {
            let mut tally = (0, 0);
            let proposed = path.file_name().is_some_and(|name| name == "proposed");
            count(&path, proposed, &mut tally);
            if tally != (0, 0) {
                out.push(Goldens {
                    dir: relative(&path),
                    approved: tally.0,
                    proposed: tally.1,
                });
            }
        } else if matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("png" | "exr" | "wav")
        ) {
            loose.0 += 1;
        }
    }
    if loose.0 > 0 {
        out.insert(
            0,
            Goldens {
                dir: relative(dir),
                approved: loose.0,
                proposed: 0,
            },
        );
    }
    out
}

/// `.mrec` and `.mnetcap` files under a game, skipping its content folders.
fn recordings(
    dir: &Path,
    game: &str,
    relative: &dyn Fn(&Path) -> String,
    out: &mut Vec<Recording>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            if name != "target" && name != "content" && name != "src" {
                recordings(&path, game, relative, out);
            }
            continue;
        }
        let capture = match path.extension().and_then(|ext| ext.to_str()) {
            Some("mrec") => false,
            Some("mnetcap") => true,
            _ => continue,
        };
        let meta = entry.metadata().ok();
        let facts = if capture {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            match stem.split('_').find(|part| is_date(part)) {
                Some(night) => format!("Net debug capture from the night of {night}"),
                None => "Net debug capture".to_string(),
            }
        } else {
            let mut head = Vec::new();
            if let Ok(mut file) = std::fs::File::open(&path) {
                use std::io::Read;
                let _ = file.by_ref().take(64).read_to_end(&mut head);
            }
            let mut facts = mrec_facts(&head);
            if path.with_extension("ron").is_file() {
                facts.push_str(" · text export beside it");
            }
            facts
        };
        out.push(Recording {
            path: relative(&path),
            game: game.to_string(),
            bytes: meta.as_ref().map_or(0, |meta| meta.len()),
            modified: meta.and_then(|meta| meta.modified().ok()),
            facts,
            capture,
        });
    }
}

/// Every problem: failing and pending checks on open tasks, report files that missed their
/// gates, golden proposals, unreadable report files, and settings and people files that
/// would not load.
pub fn problems(project: &Project, scan: Option<&Scan>) -> Vec<Problem> {
    let mut out = Vec::new();
    for task in project.tasks.iter().filter(|task| task.state.is_open()) {
        for check in &task.checks {
            let severity = match check.outcome {
                CheckOutcome::Fail => Severity::Fail,
                CheckOutcome::Pending => Severity::Pending,
                _ => continue,
            };
            let mut detail = format!("#{} {}", task.id, task.title);
            if !check.detail.is_empty() {
                detail = format!("{} · {detail}", check.detail);
            }
            out.push(Problem {
                source: Source::Check,
                severity,
                title: format!(
                    "{} {}",
                    check.name,
                    if severity == Severity::Fail {
                        "failed"
                    } else {
                        "is pending"
                    }
                ),
                detail,
                link: Link::Task(task.id),
                key: format!("task {} check {}", task.id, check.name),
                attachments: Vec::new(),
                spec_refs: Vec::new(),
            });
        }
    }
    if let Some(scan) = scan {
        for series in &scan.series {
            let what = series_title(series);
            for report in series
                .reports
                .iter()
                .filter(|report| !report.misses.is_empty())
            {
                let detail: Vec<String> = report.misses.iter().map(Miss::describe).collect();
                out.push(Problem {
                    source: Source::Report,
                    severity: Severity::Fail,
                    title: if series.nightly {
                        format!("{what} failed on {}", report.name)
                    } else {
                        format!("{what}: {} missed", report.name)
                    },
                    detail: detail.join(" · "),
                    link: Link::File(report.path.clone()),
                    key: report.path.clone(),
                    attachments: vec![report.path.clone()],
                    spec_refs: vec![format!("{VERIFY_SPEC}#{}", spec_anchor(&series.name))],
                });
            }
        }
        for goldens in scan.goldens.iter().filter(|goldens| goldens.proposed > 0) {
            out.push(Problem {
                source: Source::Report,
                severity: Severity::Pending,
                title: format!(
                    "{} proposed {} wait for a person",
                    goldens.proposed,
                    if goldens.proposed == 1 {
                        "golden"
                    } else {
                        "goldens"
                    }
                ),
                detail: format!(
                    "{} · a golden changes only with a person's approval",
                    goldens.dir
                ),
                link: Link::File(goldens.dir.clone()),
                key: format!("{} proposed", goldens.dir),
                attachments: vec![goldens.dir.clone()],
                spec_refs: vec![format!("{VERIFY_SPEC}#goldens")],
            });
        }
        for (path, error) in &scan.unreadable {
            out.push(Problem {
                source: Source::Report,
                severity: Severity::Fail,
                title: format!("{} does not read", file_name(path)),
                detail: format!("{path} · {error}"),
                link: Link::File(path.clone()),
                key: format!("{path} unreadable"),
                attachments: vec![path.clone()],
                spec_refs: vec![format!("{VERIFY_SPEC}#data-formats-and-schemas")],
            });
        }
    }
    for problem in &project.settings_problems {
        let spec = project
            .modules
            .iter()
            .find(|spec| spec.name == problem.module)
            .map(|spec| {
                spec.path
                    .to_string_lossy()
                    .replace('\\', "/")
                    .replace(".md", ".settings.ron")
            });
        let title = match &problem.key {
            Some(key) => format!("Setting {key} has a problem"),
            None if problem.module.is_empty() => "The settings files have a problem".to_string(),
            None => format!("{} settings have a problem", problem.module),
        };
        out.push(Problem {
            source: Source::Settings,
            severity: Severity::Fail,
            title,
            detail: problem.message.clone(),
            link: match &problem.key {
                Some(key) => Link::Setting(key.clone()),
                None => Link::Page(Page::Settings),
            },
            key: format!("settings {problem}"),
            attachments: spec.clone().into_iter().collect(),
            spec_refs: vec!["docs/game-engine/settings.md".into()],
        });
    }
    for problem in &project.people.problems {
        let file = problem.split(':').next().unwrap_or_default().to_string();
        out.push(Problem {
            source: Source::People,
            severity: Severity::Fail,
            title: format!("{} does not read", file_name(&file)),
            detail: problem.clone(),
            link: Link::File(file.clone()),
            key: format!("people {problem}"),
            attachments: vec![file],
            spec_refs: vec!["docs/game-engine/modules/ai-tooling/agent-orchestration.md".into()],
        });
    }
    out.sort_by(|a, b| a.severity.cmp(&b.severity).then(a.source.cmp(&b.source)));
    out
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The verification spec heading for a report folder.
fn spec_anchor(folder: &str) -> &'static str {
    match folder {
        "soak" => "network-soak",
        "hitreg" | "scenarios" => "headless-scenarios",
        "goldens" => "goldens",
        "perf" | "baselines" => "perf-gates",
        "bots" => "playtest-bots",
        _ => "gate-tiers",
    }
}

/// `soak` reads as "16-client soak" when the reports say how many clients; others by name.
fn series_title(series: &Series) -> String {
    let clients = series.reports.iter().rev().find_map(|report| {
        report
            .values
            .iter()
            .find(|(field, _)| field == "clients")
            .map(|(_, value)| value.show())
    });
    match (series.name.as_str(), clients) {
        ("soak", Some(clients)) => format!("{clients}-client soak"),
        ("soak", None) => "Soak".into(),
        ("hitreg", _) => "Hit registration".into(),
        ("matrix", _) => "Netcode matrix".into(),
        (name, _) => {
            let mut chars = name.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
                .replace(['_', '-'], " ")
        }
    }
}

/// Files a task with its plan fields, as the person at the studio, and opens it.
pub fn file_with(studio: &mut Studio, title: &str, intent: &str, kind: TaskKind, meta: TaskMeta) {
    match studio.project.create_task_with(title, intent, kind, meta) {
        Ok(id) => {
            studio.toast(format!("Filed task #{id}"));
            studio.run(Command::OpenTask(id));
        }
        Err(error) => studio.toast_failure(format!("The task was not filed. {error}")),
    }
}

/// Rescans in the background on first view, every 15 seconds, or when asked.
fn refresh(studio: &mut Studio, now: bool) {
    let state = &mut studio.reports;
    if let Some(receiver) = &state.pending {
        match receiver.try_recv() {
            Ok(scan) => {
                state.scan = Some(scan);
                state.scans += 1;
                state.pending = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => state.pending = None,
        }
    }
    let stale = state
        .scanned
        .is_none_or(|at| at.elapsed() > Duration::from_secs(15));
    if !(now || stale) {
        return;
    }
    state.scanned = Some(Instant::now());
    let root = studio.project.root.clone();
    let games = studio.project.games.clone();
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let _ = send.send(scan(&root, &games));
    });
    state.pending = Some(receive);
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    refresh(studio, false);
    let key = (studio.project.generation, studio.reports.scans);
    if studio.reports.problems_at != Some(key) {
        studio.reports.problems = problems(&studio.project, studio.reports.scan.as_ref());
        studio.reports.problems_at = Some(key);
    }
    let scanning = studio.reports.scan.is_none();
    let mut again = false;
    shell::header(
        ui,
        "Reports",
        "Problems, verification results and nightly runs, read from task checks and the report files under verify/.",
        |ui| {
            if widgets::icon_button(ui, Icon::Refresh, "Read the report files again").clicked() {
                again = true;
            }
        },
    );
    if again {
        refresh(studio, true);
    }
    let mut file: Option<Planned<'static>> = None;
    egui::ScrollArea::vertical()
        .id_salt("reports-page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 28,
                    right: 28,
                    top: 0,
                    bottom: 32,
                })
                .show(ui, |ui| {
                    problems_section(ui, studio, scanning);
                    ui.add_space(28.0);
                    if let Some(part) = trends(ui, studio) {
                        file = Some(part);
                    }
                    ui.add_space(28.0);
                    gates(ui, studio);
                    recordings_section(ui, studio);
                    ui.add_space(28.0);
                    widgets::section(ui, "STILL TO COME");
                    ui.add_space(6.0);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    for part in LATER {
                        if shell::planned(ui, &part) {
                            file = Some(part);
                        }
                    }
                });
        });
    if let Some(part) = file {
        let (title, intent) = part.task();
        shell::file_task(studio, &title, &intent);
    }
}

/// Parts of the page that wait on later phases.
const LATER: [Planned<'static>; 2] = [
    Planned {
        icon: Icon::Info,
        title: "Crash reports",
        body: "Crash reports from playtests and nightly runs, grouped by signature, each with its build, stack and the task that fixes it. Diagnostics writes a local report today, but to a path the caller picks, so there is no folder to read yet.",
        phase: "P3",
        needs: "telemetry-liveops v1 crash upload and symbolication, and a fixed folder for diagnostics' local reports",
        controls: &["Open stack", "File a fix"],
    },
    Planned {
        icon: Icon::Flag,
        title: "Nightly mission runs",
        body: "Each night's mission-runner bots: which missions completed, where a bot got stuck, with the finding, its repro command and the replay.",
        phase: "P3",
        needs: "mer_verify_bots playtest bots and findings with repro",
        controls: &["Open finding", "Copy repro"],
    },
];

fn problems_section(ui: &mut Ui, studio: &mut Studio, scanning: bool) {
    let p = studio.palette;
    let all = studio.reports.problems.clone();
    let counts: Vec<(Source, usize)> = Source::ALL
        .iter()
        .map(|source| {
            (
                *source,
                all.iter()
                    .filter(|problem| problem.source == *source)
                    .count(),
            )
        })
        .collect();
    ui.horizontal(|ui| {
        widgets::section(ui, &format!("PROBLEMS ({})", all.len()));
        widgets::text(
            ui,
            if scanning {
                "reading the report files…"
            } else {
                "failing and pending checks on open tasks, report files, settings and people files"
            },
            size::TINY,
            p.text3,
        );
    });
    ui.add_space(6.0);
    if all.is_empty() {
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0), Sense::hover());
                crate::icons::paint(ui.painter(), rect, Icon::Check, p.accent);
                widgets::text(
                    ui,
                    "Nothing failing. No open task has a failing or pending check, every report file met its gate, and the settings and people files read.",
                    size::SMALL + 0.5,
                    p.text2,
                );
            });
        });
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        if widgets::chip(
            ui,
            &format!("All {}", all.len()),
            studio.reports.source.is_none(),
        )
        .clicked()
        {
            studio.reports.source = None;
        }
        for (source, count) in &counts {
            if *count == 0 {
                continue;
            }
            let on = studio.reports.source == Some(*source);
            if widgets::chip(ui, &format!("{} {count}", source.label()), on).clicked() {
                studio.reports.source = if on { None } else { Some(*source) };
            }
        }
    });
    ui.add_space(8.0);
    let shown: Vec<&Problem> = all
        .iter()
        .filter(|problem| {
            studio
                .reports
                .source
                .is_none_or(|source| problem.source == source)
        })
        .collect();
    let limit = if studio.reports.show_all {
        shown.len()
    } else {
        shown.len().min(PROBLEM_ROWS)
    };
    let mut open = None;
    let mut file = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, problem) in shown.iter().take(limit).enumerate() {
            if index > 0 {
                widgets::divider(ui);
            }
            let filed = match &problem.link {
                Link::Task(id) => Some(*id),
                _ => {
                    let origin = problem.origin();
                    studio
                        .project
                        .tasks
                        .iter()
                        .rev()
                        .find(|task| task.meta.origin == origin)
                        .map(|task| task.id)
                }
            };
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
            }
            let color = match problem.severity {
                Severity::Fail => p.danger,
                Severity::Pending => p.review,
            };
            ui.painter()
                .circle_filled(pos2(rect.left() + 12.0, rect.center().y - 8.0), 3.5, color);
            let action_w = 120.0;
            let text_w = rect.width() - 36.0 - action_w;
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(rect.left() + 26.0, rect.center().y - 8.0),
                &problem.title,
                theme::strong(size::SMALL + 0.5),
                p.text,
                text_w,
            );
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(rect.left() + 26.0, rect.center().y + 9.0),
                &format!("{} · {}", problem.source.label(), problem.detail),
                theme::body(size::SMALL),
                p.text3,
                text_w,
            );
            let action = Rect::from_min_size(
                pos2(rect.right() - action_w, rect.center().y - 16.0),
                vec2(action_w - 6.0, 32.0),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(action)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            match filed {
                Some(id) => {
                    if widgets::button(&mut child, Tone::Ghost, None, &format!("Task #{id}"))
                        .on_hover_text("Open the task")
                        .clicked()
                    {
                        open = Some(Link::Task(id));
                    }
                }
                None => {
                    if widgets::button(&mut child, Tone::Secondary, Some(Icon::Plus), "File a task")
                        .on_hover_text("File a bug with this problem, its file and the spec section it answers to")
                        .clicked()
                    {
                        file = Some((*problem).clone());
                    }
                }
            }
            let hint = match &problem.link {
                Link::Task(id) => format!("Open task #{id}"),
                Link::File(path) => format!("Open {path}"),
                Link::Setting(key) => format!("Open {key} in Settings"),
                Link::Page(page) => format!("Open {}", page.label()),
            };
            if response
                .on_hover_text(format!("{}\n{}\n\n{hint}", problem.title, problem.detail))
                .clicked()
            {
                open = Some(problem.link.clone());
            }
        }
    });
    if shown.len() > PROBLEM_ROWS {
        ui.add_space(4.0);
        let label = if studio.reports.show_all {
            "Show fewer".to_string()
        } else {
            format!("Show all {}", shown.len())
        };
        if widgets::button(ui, Tone::Ghost, None, &label).clicked() {
            studio.reports.show_all = !studio.reports.show_all;
        }
    }
    if let Some(link) = open {
        follow(studio, link);
    }
    if let Some(problem) = file {
        // The game whose files the problem is about, else the game the studio shows.
        let game = problem
            .attachments
            .iter()
            .find_map(|path| path.strip_prefix("engine/games/")?.split('/').next())
            .map(str::to_string)
            .unwrap_or_else(|| studio.game().unwrap_or_default().to_string());
        let meta = TaskMeta {
            game,
            origin: problem.origin(),
            attachments: problem.attachments.clone(),
            spec_refs: problem.spec_refs.clone(),
            ..TaskMeta::default()
        };
        let intent = format!(
            "{}.\n\n{}\n\nDone when the report passes again, or the reason it cannot is written down.",
            problem.title, problem.detail
        );
        file_with(studio, &problem.title, &intent, TaskKind::Bug, meta);
    }
}

/// Opens what a problem points at.
fn follow(studio: &mut Studio, link: Link) {
    match link {
        Link::Task(id) => studio.run(Command::OpenTask(id)),
        Link::Setting(key) => studio.run(Command::OpenSetting(key)),
        Link::Page(page) => studio.run(Command::Go(page)),
        Link::File(path) => {
            if studio.project.assets.iter().any(|asset| asset.path == path) {
                studio.run(Command::OpenAsset(path));
            } else {
                studio.run(Command::Copy(path, "the path"));
            }
        }
    }
}

/// Nightly series as strips of nights against their gates, and other result sets as counts.
/// Returns a planned part whose "File a task" was clicked.
fn trends(ui: &mut Ui, studio: &mut Studio) -> Option<Planned<'static>> {
    let p = studio.palette;
    let scan = studio.reports.scan.clone()?;
    widgets::section(ui, "NIGHTLY TRENDS");
    ui.add_space(6.0);
    let mut open = None;
    let mut file = None;
    let nightly: Vec<&Series> = scan.series.iter().filter(|series| series.nightly).collect();
    for series in &nightly {
        if let Some(path) = trend_card(ui, studio, &scan, series) {
            open = Some(path);
        }
        ui.add_space(12.0);
    }
    for (name, title, body) in [
        (
            "soak",
            "Soak trend",
            "Each night's soak against the gate thresholds, with the green streak the phase plan asks for. Appears when nightly soak reports are written under a game's verify/soak/ folder.",
        ),
        (
            "matrix",
            "Netcode matrix trend",
            "Each night's run of the netcode test matrix (latency, jitter, loss, tick rate) against its gate. Appears when nightly matrix reports are written under a game's verify/matrix/ folder.",
        ),
    ] {
        if nightly.iter().any(|series| series.name == name) {
            continue;
        }
        let part = Planned {
            icon: Icon::Chart,
            title,
            body,
            phase: "P3",
            needs: "nightly reports from mer_verify",
            controls: &["Open night", "File a regression"],
        };
        if shell::planned(ui, &part) {
            file = Some(part);
        }
        ui.add_space(12.0);
    }
    let others: Vec<&Series> = scan
        .series
        .iter()
        .filter(|series| !series.nightly)
        .collect();
    if !others.is_empty() {
        ui.add_space(16.0);
        widgets::section(ui, "RESULTS");
        ui.add_space(6.0);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, series) in others.iter().enumerate() {
                if index > 0 {
                    widgets::divider(ui);
                }
                let missed = series
                    .reports
                    .iter()
                    .filter(|report| !report.misses.is_empty())
                    .count();
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
                }
                let color = if missed > 0 { p.danger } else { p.accent };
                ui.painter()
                    .circle_filled(pos2(rect.left() + 12.0, rect.center().y), 3.5, color);
                let title = if series.game.is_empty() {
                    series_title(series)
                } else {
                    format!("{} · {}", series_title(series), series.game)
                };
                ui.painter().text(
                    pos2(rect.left() + 26.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &title,
                    theme::strong(size::SMALL + 0.5),
                    p.text,
                );
                let gate = if series.gates.is_empty() {
                    "no gate names this folder".to_string()
                } else {
                    format!("gate {}", series.gates.join(", "))
                };
                ui.painter().text(
                    pos2(rect.right() - 10.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!(
                        "{} results · {} · {gate}",
                        series.reports.len(),
                        if missed == 0 {
                            "all within the gate".to_string()
                        } else {
                            format!("{missed} missed")
                        }
                    ),
                    theme::body(size::SMALL),
                    if missed > 0 { p.danger } else { p.text3 },
                );
                if response
                    .on_hover_text(format!("{} in {}", series_title(series), series.dir))
                    .clicked()
                {
                    studio.reports.source = Some(Source::Report);
                }
            }
        });
    }
    if let Some(path) = open {
        follow(studio, Link::File(path));
    }
    file
}

/// One nightly series: a square per night, the streak against the plan's target, and what each
/// night missed on hover. Returns a night's file when clicked.
fn trend_card(ui: &mut Ui, studio: &Studio, scan: &Scan, series: &Series) -> Option<String> {
    let p = studio.palette;
    let mut open = None;
    let streak = series.streak();
    let target = scan.targets.get(&series.game);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let title = if series.game.is_empty() {
                series_title(series)
            } else {
                format!("{} · {}", series_title(series), series.game)
            };
            widgets::strong(ui, &title, size::HEADING);
            for gate in &series.gates {
                widgets::pill(ui, gate, p.text2);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, color) = match target {
                    Some((nights, _)) if streak >= *nights => {
                        (format!("Green {streak} nights · target met"), p.accent)
                    }
                    Some((nights, _)) => (
                        format!("Green {streak} of {nights} nights"),
                        if streak == 0 { p.danger } else { p.review },
                    ),
                    None => (format!("Green {streak} nights in a row"), p.text2),
                };
                widgets::pill(ui, &text, color);
            });
        });
        let failed = series
            .reports
            .iter()
            .filter(|report| !report.misses.is_empty())
            .count();
        let gate_files: Vec<&str> = scan
            .gates
            .iter()
            .filter(|gate| series.gates.contains(&gate.id))
            .map(|gate| gate.path.as_str())
            .collect();
        widgets::text(
            ui,
            &format!(
                "{} nights in {} · {failed} red · {}",
                series.reports.len(),
                series.dir,
                if gate_files.is_empty() {
                    "no gate names this folder, so only yes/no results count".to_string()
                } else {
                    format!("thresholds from {}", gate_files.join(", "))
                }
            ),
            size::SMALL,
            p.text3,
        );
        ui.add_space(10.0);
        let cell = vec2(22.0, 30.0);
        let gap = 4.0;
        let per_row = ((ui.available_width() + gap) / (cell.x + gap))
            .floor()
            .max(1.0) as usize;
        for row in series.reports.chunks(per_row) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for report in row {
                    let (rect, response) = ui.allocate_exact_size(cell, Sense::click());
                    let pass = report.misses.is_empty();
                    let color = if pass { p.accent } else { p.danger };
                    let fill = if response.hovered() {
                        color
                    } else {
                        color.gamma_multiply(if pass { 0.55 } else { 0.8 })
                    };
                    ui.painter().rect_filled(rect, 5, fill);
                    let captures: Vec<&Recording> = scan
                        .recordings
                        .iter()
                        .filter(|recording| {
                            recording.capture && recording.path.contains(&report.name)
                        })
                        .collect();
                    if !captures.is_empty() {
                        ui.painter().circle_filled(
                            pos2(rect.center().x, rect.bottom() - 6.0),
                            2.0,
                            p.on_accent,
                        );
                    }
                    let mut hover =
                        format!("{} · {}\n", report.name, if pass { "green" } else { "red" });
                    for miss in &report.misses {
                        hover.push_str(&format!("\n{}", miss.describe()));
                    }
                    if !report.misses.is_empty() {
                        hover.push('\n');
                    }
                    for (field, value) in &report.values {
                        hover.push_str(&format!("\n{field}: {}", value.show()));
                    }
                    for capture in &captures {
                        hover.push_str(&format!("\n\nCapture: {}", capture.path));
                    }
                    hover.push_str(&format!("\n\n{}", report.path));
                    if response
                        .on_hover_text(egui::RichText::new(hover).font(theme::mono(size::TINY)))
                        .clicked()
                    {
                        open = Some(report.path.clone());
                    }
                }
            });
        }
        if let (Some(first), Some(last)) = (series.reports.first(), series.reports.last()) {
            // Dates under the first and last squares of the first row.
            let shown = series.reports.len().min(per_row) as f32;
            let strip = (shown * (cell.x + gap) - gap).max(160.0);
            let (rect, _) = ui.allocate_exact_size(vec2(strip, 16.0), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                Align2::LEFT_CENTER,
                &first.name,
                theme::body(size::TINY),
                p.text3,
            );
            if series.reports.len() > 1 {
                ui.painter().text(
                    rect.right_center(),
                    Align2::RIGHT_CENTER,
                    &last.name,
                    theme::body(size::TINY),
                    p.text3,
                );
            }
        }
        if let Some((nights, plan)) = target {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                widgets::progress_bar(
                    ui,
                    streak as f32 / (*nights).max(1) as f32,
                    if streak >= *nights {
                        p.accent
                    } else {
                        p.review
                    },
                    160.0,
                );
                widgets::text(
                    ui,
                    &format!("The phase plan asks for {nights} green nights in a row ({plan})."),
                    size::SMALL,
                    p.text3,
                );
            });
        }
        widgets::text(
            ui,
            "A night is red when a value is past its gate's threshold, or a yes/no result is no. A dot marks a night with a capture.",
            size::TINY,
            p.text3,
        );
    });
    open
}

/// The gate definitions found, with their thresholds.
fn gates(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(scan) = studio.reports.scan.clone() else {
        return;
    };
    if scan.gates.is_empty() {
        return;
    }
    widgets::section(ui, &format!("GATES ({})", scan.gates.len()));
    ui.add_space(6.0);
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, gate) in scan.gates.iter().enumerate() {
            if index > 0 {
                widgets::divider(ui);
            }
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
            }
            let y = rect.center().y;
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(rect.left() + 8.0, y),
                &gate.id,
                theme::mono(size::SMALL),
                p.text,
                200.0,
            );
            let what = [gate.kind.as_str(), gate.trigger.as_str()]
                .iter()
                .filter(|part| !part.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · ");
            ui.painter().text(
                pos2(rect.left() + 216.0, y),
                Align2::LEFT_CENTER,
                &what,
                theme::body(size::SMALL),
                p.text2,
            );
            let limits: Vec<String> = gate
                .thresholds
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{key} {} {}",
                        if is_floor(key) { "≥" } else { "≤" },
                        value.show()
                    )
                })
                .collect();
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(rect.left() + 380.0, y),
                &limits.join(" · "),
                theme::body(size::SMALL),
                p.text3,
                (rect.width() - 390.0).max(0.0),
            );
            if response
                .on_hover_text(format!(
                    "{}\n\nGate definitions are protected: changing a threshold needs a person.",
                    gate.path
                ))
                .clicked()
            {
                open = Some(gate.path.clone());
            }
        }
    });
    ui.add_space(28.0);
    if let Some(path) = open {
        follow(studio, Link::File(path));
    }
}

/// Replays and captures with what their files say, and goldens by folder.
fn recordings_section(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(scan) = studio.reports.scan.clone() else {
        return;
    };
    widgets::section(ui, "REPLAYS AND CAPTURES");
    ui.add_space(6.0);
    if scan.recordings.is_empty() {
        widgets::paragraph(
            ui,
            "No .mrec replays or .mnetcap captures under the games yet. Input recordings land beside the tests that play them, and net debug captures beside the soak that took them.",
            p.text3,
        );
    } else {
        let replays = scan.recordings.iter().filter(|rec| !rec.capture).count();
        widgets::text(
            ui,
            &format!(
                "{replays} replays and {} captures, newest first",
                scan.recordings.len() - replays
            ),
            size::TINY,
            p.text3,
        );
        ui.add_space(4.0);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, recording) in scan.recordings.iter().take(12).enumerate() {
                if index > 0 {
                    widgets::divider(ui);
                }
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
                let icon_rect = Rect::from_center_size(
                    pos2(rect.left() + 14.0, rect.center().y),
                    vec2(16.0, 16.0),
                );
                crate::icons::paint(
                    ui.painter(),
                    icon_rect,
                    if recording.capture {
                        Icon::Signal
                    } else {
                        Icon::Play
                    },
                    p.text2,
                );
                let text_w = rect.width() - 190.0;
                widgets::paint_truncated_centered(
                    ui.painter(),
                    pos2(rect.left() + 34.0, rect.center().y - 8.0),
                    file_name(&recording.path),
                    theme::strong(size::SMALL + 0.5),
                    p.text,
                    text_w,
                );
                let age = recording
                    .modified
                    .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|since| widgets::ago(since.as_millis() as u64))
                    .unwrap_or_default();
                widgets::paint_truncated_centered(
                    ui.painter(),
                    pos2(rect.left() + 34.0, rect.center().y + 9.0),
                    &format!(
                        "{} · {} · {} · {age}",
                        recording.game,
                        recording.facts,
                        widgets::bytes(recording.bytes)
                    ),
                    theme::body(size::SMALL),
                    p.text3,
                    text_w,
                );
                let button = Rect::from_min_size(
                    pos2(rect.right() - 150.0, rect.center().y - 16.0),
                    vec2(144.0, 32.0),
                );
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(button)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                shell::soon(
                    &mut child,
                    Tone::Ghost,
                    Some(Icon::World),
                    "Open in World",
                    "Replays and captures play in the replay viewer, which arrives in P6 with gameplay-framework and replication's ReplayReader.",
                );
                response.on_hover_text(&recording.path);
            }
        });
        if scan.recordings.len() > 12 {
            ui.add_space(4.0);
            widgets::text(
                ui,
                &format!("and {} more", scan.recordings.len() - 12),
                size::SMALL,
                p.text3,
            );
        }
    }
    if !scan.goldens.is_empty() {
        ui.add_space(20.0);
        widgets::section(ui, "GOLDENS");
        ui.add_space(6.0);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            for goldens in &scan.goldens {
                ui.horizontal(|ui| {
                    widgets::cell(ui, &goldens.dir, 420.0, theme::mono(size::SMALL), p.text2);
                    widgets::text(
                        ui,
                        &format!("{} approved", goldens.approved),
                        size::SMALL,
                        p.text2,
                    );
                    if goldens.proposed > 0 {
                        widgets::text(
                            ui,
                            &format!("· {} proposed", goldens.proposed),
                            size::SMALL,
                            p.review,
                        );
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOAK_GATE: &str = "// Protected.\n(id: \"net.soak.16\", kind: NetSoak, trigger: Nightly, thresholds: (downstream_kbps_avg: 28.0, upstream_kbps: 8.0, server_tick_ms: 3.0))";

    #[test]
    fn gates_read_with_their_bare_names() {
        let gate = parse_gate(SOAK_GATE, "engine/verify/gates/net_soak_16.ron").unwrap();
        assert_eq!(gate.id, "net.soak.16");
        assert_eq!(gate.kind, "NetSoak");
        assert_eq!(gate.trigger, "Nightly");
        assert_eq!(gate.thresholds.len(), 3);
        assert!(gate_names(&gate, "soak"));
        assert!(!gate_names(&gate, "hitreg"));
        let quoted = parse_gate("(kind: \"Bot\", scope: \"tier-one\")", "a/gate.bot.ron").unwrap();
        assert_eq!(
            (quoted.id.as_str(), quoted.kind.as_str()),
            ("gate.bot", "Bot")
        );
        assert!(parse_gate("(id: ", "x.ron").is_err());
    }

    #[test]
    fn nights_miss_on_thresholds_and_false_results() {
        let gate = parse_gate(SOAK_GATE, "g.ron").unwrap();
        let floor = parse_gate(
            "(id: \"netcode.hitreg\", thresholds: (agreement_pct: 98.0))",
            "h.ron",
        )
        .unwrap();
        let report: ron::Value = ron::from_str(
            "(night: \"2026-10-09\", clients: 16, server_tick_ms_p99: 3.4, upstream_kbps_avg: 6.2, downstream_kbps_avg: 27.7, mission_completed: false)",
        )
        .unwrap();
        let found = misses(&fields(&report), &[&gate]);
        let names: Vec<&str> = found.iter().map(|miss| miss.field.as_str()).collect();
        assert_eq!(names, ["mission_completed", "server_tick_ms_p99"]);
        assert_eq!(
            found[1].describe(),
            "server_tick_ms_p99 3.4 is over the net.soak.16 limit of 3"
        );
        let low = [("agreement_pct".to_string(), Value::Number(96.8))];
        assert_eq!(misses(&low, &[&floor]).len(), 1, "agreement is a floor");
        let fine = [("agreement_pct".to_string(), Value::Number(98.9))];
        assert!(misses(&fine, &[&floor]).is_empty());
    }

    #[test]
    fn plans_and_names_read() {
        assert_eq!(
            green_nights("- [ ] Netcode test matrix and 16-client soaks run nightly and stay green for 10 nights."),
            Some(10)
        );
        assert_eq!(green_nights("green for good"), None);
        assert!(is_date("2026-10-09"));
        assert!(!is_date("ironbark_9"));
        assert_eq!(
            ident_field("(kind: Manual, x: 1)", "kind").as_deref(),
            Some("Manual")
        );
        assert_eq!(
            ident_field("(subkind: A, kind: B)", "kind").as_deref(),
            Some("B")
        );
    }

    #[test]
    fn mrec_headers_read() {
        let mut bytes = b"MREC".to_vec();
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(9u64.to_le_bytes());
        bytes.extend(42u64.to_le_bytes());
        bytes.extend(100u64.to_le_bytes());
        bytes.push(2);
        assert_eq!(
            mrec_facts(&bytes),
            "Input recording v2 · 2 players · seed 42 · from tick 100"
        );
        assert!(mrec_facts(b"junk").starts_with("Not an input recording"));
    }

    #[test]
    fn a_seeded_project_scans() {
        let dir = std::env::temp_dir().join(format!("mer_reports_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("engine/games/demo");
        std::fs::create_dir_all(game.join("verify/soak")).unwrap();
        std::fs::create_dir_all(game.join("verify/goldens/base/proposed")).unwrap();
        std::fs::create_dir_all(game.join("tests")).unwrap();
        std::fs::create_dir_all(dir.join("engine/verify/gates")).unwrap();
        std::fs::write(dir.join("engine/verify/gates/net_soak_16.ron"), SOAK_GATE).unwrap();
        for (night, tick) in [
            ("2026-10-01", 2.0),
            ("2026-10-02", 3.5),
            ("2026-10-03", 2.2),
        ] {
            std::fs::write(
                game.join(format!("verify/soak/{night}.ron")),
                format!("(night: \"{night}\", clients: 16, server_tick_ms_p99: {tick})"),
            )
            .unwrap();
        }
        std::fs::write(game.join("verify/soak/broken.ron"), "(night: ").unwrap();
        std::fs::write(game.join("verify/goldens/base/a.png"), b"x").unwrap();
        std::fs::write(game.join("verify/goldens/base/proposed/a.png"), b"x").unwrap();
        std::fs::write(game.join("tests/run.mrec"), b"MREC").unwrap();
        let scan = scan(&dir, &["demo".to_string()]);
        assert_eq!(scan.gates.len(), 1);
        let soak = &scan.series[0];
        assert!(soak.nightly);
        assert_eq!(soak.reports.len(), 3);
        assert_eq!(soak.gates, ["net.soak.16"]);
        assert_eq!(soak.streak(), 1);
        assert_eq!(soak.reports[1].misses.len(), 1);
        assert_eq!(scan.unreadable.len(), 1);
        assert_eq!(
            scan.goldens,
            [Goldens {
                dir: "engine/games/demo/verify/goldens/base".into(),
                approved: 1,
                proposed: 1
            }]
        );
        assert_eq!(scan.recordings.len(), 1);
        let project = crate::project::Project::open(&dir);
        let found = problems(&project, Some(&scan));
        assert!(found
            .iter()
            .any(|problem| problem.title == "16-client soak failed on 2026-10-02"));
        assert!(found
            .iter()
            .any(|problem| problem.title.contains("proposed golden")));
        assert!(found
            .iter()
            .any(|problem| problem.title == "broken.ron does not read"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
