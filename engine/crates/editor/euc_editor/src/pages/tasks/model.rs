//! What the board, Review and Home derive from tasks: filter matching, who must approve, the
//! order reviews come in, and the plan fields' text form. Nothing here draws, so it is tested
//! on its own.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use euc_agents::{CheckOutcome, Priority, Risk, Task, TaskKind, TaskState};
use serde_json::{Map, Value};

use crate::git::ChangedFile;
use crate::pages::home::kind_label;
use crate::people::{glob, People};

/// "1,148".
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What a person typed in the filter: `#123` picks that task alone, other words must all
/// appear somewhere in the task.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub ids: Vec<u64>,
    pub words: Vec<String>,
}

impl Query {
    pub fn parse(text: &str) -> Self {
        let mut query = Query::default();
        for word in text.split_whitespace() {
            let id = word
                .strip_prefix('#')
                .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|digits| digits.parse().ok());
            match id {
                Some(id) => query.ids.push(id),
                None => query.words.push(word.to_lowercase()),
            }
        }
        query
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty() && self.words.is_empty()
    }

    /// `haystack` is [`haystack`] of the task.
    pub fn matches(&self, id: u64, haystack: &str) -> bool {
        (self.ids.is_empty() || self.ids.contains(&id))
            && self.words.iter().all(|word| haystack.contains(word))
    }
}

/// Everything the text filter looks through, lower case: title, intent, notes and who wrote
/// them, the creator, the assignee and the plan fields.
pub fn haystack(task: &Task) -> String {
    let meta = &task.meta;
    let mut text = format!(
        "{} {} {} {} {} {} {} {} {} {} {}",
        task.title,
        task.intent,
        kind_label(task.kind),
        task.created_by,
        meta.assignee,
        meta.game,
        meta.milestone,
        meta.area,
        meta.chapter,
        meta.origin,
        meta.labels.join(" "),
    );
    for note in &task.notes {
        text.push(' ');
        text.push_str(&note.author);
        text.push(' ');
        text.push_str(&note.text);
    }
    text.to_lowercase()
}

/// Which game's tasks the board shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum GameFilter {
    /// The game picked in the sidebar.
    #[default]
    Active,
    All,
    Only(String),
}

/// The board's filters. Tasks with no game always show, whatever game is picked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Filter {
    pub text: String,
    pub kind: Option<TaskKind>,
    pub game: GameFilter,
    pub milestone: Option<String>,
    pub area: Option<String>,
    pub chapter: Option<String>,
    pub assignee: Option<String>,
    pub priority: Option<Priority>,
    pub risk: Option<Risk>,
}

impl Filter {
    /// True when a filter other than the game is set, so "Clear" has something to clear.
    pub fn is_set(&self) -> bool {
        !self.text.trim().is_empty()
            || self.kind.is_some()
            || self.game != GameFilter::Active
            || self.milestone.is_some()
            || self.area.is_some()
            || self.chapter.is_some()
            || self.assignee.is_some()
            || self.priority.is_some()
            || self.risk.is_some()
    }

    /// The game this filter keeps, when it keeps one.
    pub fn game<'a>(&'a self, active: Option<&'a str>) -> Option<&'a str> {
        match &self.game {
            GameFilter::Active => active,
            GameFilter::All => None,
            GameFilter::Only(game) => Some(game),
        }
    }

    pub fn keeps(&self, task: &Task, haystack: &str, query: &Query, active: Option<&str>) -> bool {
        let meta = &task.meta;
        let same = |want: &Option<String>, have: &str| want.as_deref().is_none_or(|w| w == have);
        // A task asked for by number shows whatever game it is for.
        let game = !query.ids.is_empty()
            || self
                .game(active)
                .is_none_or(|game| meta.game.is_empty() || meta.game == game);
        game && self.kind.is_none_or(|kind| task.kind == kind)
            && same(&self.milestone, &meta.milestone)
            && same(&self.area, &meta.area)
            && same(&self.chapter, &meta.chapter)
            && same(&self.assignee, &meta.assignee)
            && self
                .priority
                .is_none_or(|priority| meta.priority == priority)
            && self.risk.is_none_or(|risk| meta.risk == risk)
            && query.matches(task.id, haystack)
    }
}

/// The values the plan fields hold across the board, for the filter menus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facets {
    pub games: Vec<String>,
    pub milestones: Vec<String>,
    pub areas: Vec<String>,
    pub chapters: Vec<String>,
    pub assignees: Vec<String>,
}

impl Facets {
    pub fn of(tasks: &[Task], games: &[String]) -> Self {
        let mut sets: [BTreeSet<&str>; 5] = Default::default();
        sets[0].extend(games.iter().map(String::as_str));
        for task in tasks {
            let meta = &task.meta;
            for (set, value) in sets.iter_mut().zip([
                &meta.game,
                &meta.milestone,
                &meta.area,
                &meta.chapter,
                &meta.assignee,
            ]) {
                if !value.is_empty() {
                    set.insert(value);
                }
            }
        }
        let [games, milestones, areas, chapters, assignees] =
            sets.map(|set| set.into_iter().map(str::to_string).collect());
        Self {
            games,
            milestones,
            areas,
            chapters,
            assignees,
        }
    }
}

/// The uncommitted files a task's write set covers.
pub fn touched(task: &Task, changes: &[ChangedFile]) -> Vec<String> {
    if task.meta.write_set.is_empty() {
        return Vec::new();
    }
    changes
        .iter()
        .filter(|file| {
            task.meta
                .write_set
                .iter()
                .any(|pattern| glob(pattern, &file.path))
        })
        .map(|file| file.path.clone())
        .collect()
}

/// Where a task in review stands: who must approve it, what its checks say, and whether the
/// person at the studio may approve it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    /// Roles or names, from the task and the protected areas its files touch.
    pub required: Vec<String>,
    /// True when one of its files is in a protected area.
    pub protected: bool,
    /// Uncommitted files its write set covers.
    pub touched: Vec<String>,
    pub passing: usize,
    pub failing: usize,
    pub pending: usize,
    /// Why the person may not approve it, when they may not.
    pub refused: Option<String>,
    /// When it last went to review, or its last change.
    pub waiting_since: u64,
}

impl Standing {
    pub fn of(task: &Task, people: &People, changes: &[ChangedFile], person: &str) -> Self {
        let touched = touched(task, changes);
        let protected = touched
            .iter()
            .chain(&task.meta.write_set)
            .any(|path| people.protected(path).is_some());
        let outcome = |want| {
            task.checks
                .iter()
                .filter(|check| check.outcome == want)
                .count()
        };
        Self {
            required: people.required(task, &touched),
            protected,
            passing: outcome(CheckOutcome::Pass),
            failing: outcome(CheckOutcome::Fail),
            pending: outcome(CheckOutcome::Pending),
            refused: people.may_approve(task, &touched, person).err(),
            waiting_since: task
                .notes
                .iter()
                .rev()
                .find(|note| note.state == Some(TaskState::Review))
                .map_or(task.updated_ms, |note| note.at_ms),
            touched,
        }
    }

    /// Needs a named person: high risk, approvers named on the task, or a protected area.
    pub fn needs_named(&self, task: &Task) -> bool {
        task.meta.risk == Risk::HumanRequired || self.protected || !task.meta.approvers.is_empty()
    }

    /// "3 pass · 1 fail", or empty when there are no checks.
    pub fn checks_summary(&self) -> String {
        let parts: Vec<String> = [
            (self.passing, "pass"),
            (self.failing, "fail"),
            (self.pending, "pending"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, word)| format!("{n} {word}"))
        .collect();
        parts.join(" · ")
    }

    /// "network-lead, Jo", "Any named person" or "Any person".
    pub fn approvers(&self, task: &Task) -> String {
        if self.required.is_empty() && self.needs_named(task) {
            "Any named person".into()
        } else if self.required.is_empty() {
            "Any person".into()
        } else {
            self.required.join(", ")
        }
    }
}

/// Riskiest first: needs a named person or touches a protected area, then failing checks,
/// then priority, then the longest wait.
pub fn rank(task: &Task, standing: &Standing) -> (bool, bool, Reverse<Priority>, u64, u64) {
    (
        !standing.needs_named(task),
        standing.failing == 0,
        Reverse(task.meta.priority),
        standing.waiting_since,
        task.id,
    )
}

/// How Review groups what waits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GroupBy {
    /// The milestone a task is for.
    #[default]
    Intent,
    Area,
    Kind,
    Game,
    Approver,
}

impl GroupBy {
    pub const ALL: [GroupBy; 5] = [
        GroupBy::Intent,
        GroupBy::Area,
        GroupBy::Kind,
        GroupBy::Game,
        GroupBy::Approver,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GroupBy::Intent => "Milestone",
            GroupBy::Area => "Area",
            GroupBy::Kind => "Kind",
            GroupBy::Game => "Game",
            GroupBy::Approver => "Who must approve",
        }
    }

    /// The group `task` falls in, as people read it.
    pub fn key(self, task: &Task, standing: &Standing) -> String {
        let or = |value: &str, none: &str| {
            if value.is_empty() {
                none.to_string()
            } else {
                value.to_string()
            }
        };
        match self {
            GroupBy::Intent => or(&task.meta.milestone, "No milestone"),
            GroupBy::Area => or(&task.meta.area, "No area"),
            GroupBy::Kind => kind_label(task.kind),
            GroupBy::Game => or(&task.meta.game, "No game"),
            GroupBy::Approver => standing.approvers(task),
        }
    }
}

/// One group on Review: its name and its tasks, riskiest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub ids: Vec<u64>,
}

/// Groups `items` by `by`, each riskiest first, and the groups by their riskiest task.
pub fn group(items: &[(&Task, &Standing)], by: GroupBy) -> Vec<Group> {
    let mut sorted: Vec<&(&Task, &Standing)> = items.iter().collect();
    sorted.sort_by_key(|(task, standing)| rank(task, standing));
    let mut groups: Vec<Group> = Vec::new();
    for (task, standing) in sorted {
        let name = by.key(task, standing);
        match groups.iter_mut().find(|group| group.name == name) {
            Some(group) => group.ids.push(task.id),
            None => groups.push(Group {
                name,
                ids: vec![task.id],
            }),
        }
    }
    groups
}

/// The plan fields as a person edits them: lists as comma-separated text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanDraft {
    pub game: String,
    pub milestone: String,
    pub area: String,
    pub chapter: String,
    pub priority: Priority,
    pub risk: Risk,
    pub assignee: String,
    pub approvers: String,
    pub labels: String,
    pub depends_on: String,
    pub spec_refs: String,
}

impl PlanDraft {
    pub fn of(task: &Task) -> Self {
        let meta = &task.meta;
        Self {
            game: meta.game.clone(),
            milestone: meta.milestone.clone(),
            area: meta.area.clone(),
            chapter: meta.chapter.clone(),
            priority: meta.priority,
            risk: meta.risk,
            assignee: meta.assignee.clone(),
            approvers: meta.approvers.join(", "),
            labels: meta.labels.join(", "),
            depends_on: meta
                .depends_on
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", "),
            spec_refs: meta.spec_refs.join("\n"),
        }
    }

    /// The fields that differ from `task`, as `TaskChange::meta` takes them. An emptied field
    /// is `null`, which clears it.
    pub fn changes(&self, task: &Task) -> Result<Map<String, Value>, String> {
        let meta = &task.meta;
        let mut map = Map::new();
        let text = |value: &str| {
            let value = value.trim();
            if value.is_empty() {
                Value::Null
            } else {
                Value::String(value.to_string())
            }
        };
        for (key, new, old) in [
            ("game", &self.game, &meta.game),
            ("milestone", &self.milestone, &meta.milestone),
            ("area", &self.area, &meta.area),
            ("chapter", &self.chapter, &meta.chapter),
            ("assignee", &self.assignee, &meta.assignee),
        ] {
            if new.trim() != old {
                map.insert(key.into(), text(new));
            }
        }
        if self.priority != meta.priority {
            map.insert("priority".into(), self.priority.as_str().into());
        }
        if self.risk != meta.risk {
            map.insert("risk".into(), self.risk.as_str().into());
        }
        let strings = |values: Vec<String>| {
            if values.is_empty() {
                Value::Null
            } else {
                Value::from(values)
            }
        };
        for (key, new, old) in [
            ("approvers", list(&self.approvers), &meta.approvers),
            ("labels", list(&self.labels), &meta.labels),
            ("spec_refs", list(&self.spec_refs), &meta.spec_refs),
        ] {
            if &new != old {
                map.insert(key.into(), strings(new));
            }
        }
        let depends = ids(&self.depends_on)?;
        if depends.contains(&task.id) {
            return Err(format!("A task cannot depend on itself (#{}).", task.id));
        }
        if depends != meta.depends_on {
            map.insert(
                "depends_on".into(),
                if depends.is_empty() {
                    Value::Null
                } else {
                    Value::from(depends)
                },
            );
        }
        Ok(map)
    }
}

/// Comma or line separated words, trimmed, with blanks dropped.
pub fn list(text: &str) -> Vec<String> {
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// Task ids such as `#12, 40`.
pub fn ids(text: &str) -> Result<Vec<u64>, String> {
    let mut ids = Vec::new();
    for item in text.split([',', '\n', ' ']).map(str::trim) {
        if item.is_empty() {
            continue;
        }
        let id = item
            .trim_start_matches('#')
            .parse::<u64>()
            .map_err(|_| format!("\"{item}\" is not a task number. Write them like #12, #40."))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::ProtectedArea;
    use euc_agents::{Check, TaskMeta, TaskNote};

    fn task(id: u64, meta: TaskMeta) -> Task {
        Task {
            id,
            title: format!("Task {id}"),
            intent: "The stall sells coins.".into(),
            kind: TaskKind::Feature,
            state: TaskState::Review,
            created_by: "claude-code".into(),
            created_ms: 0,
            updated_ms: id,
            meta,
            checks: Vec::new(),
            decisions: Vec::new(),
            runs: Vec::new(),
            notes: vec![TaskNote {
                at_ms: 1,
                author: "Sam".into(),
                text: "Checked the security gate".into(),
                state: None,
            }],
        }
    }

    #[test]
    fn counts_have_separators() {
        assert_eq!(count(7), "7");
        assert_eq!(count(1148), "1,148");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn hash_ids_match_exactly_and_words_search_notes() {
        let t = task(31, TaskMeta::default());
        let hay = haystack(&t);
        assert!(Query::parse("#31").matches(31, &hay));
        assert!(!Query::parse("#31").matches(310, &hay));
        assert!(Query::parse("security").matches(31, &hay), "notes count");
        assert!(
            Query::parse("sam coins").matches(31, &hay),
            "authors and intent"
        );
        assert!(!Query::parse("#31 missing").matches(31, &hay));
        let words = Query::parse("#abc");
        assert_eq!(words.words, ["#abc"]);
    }

    #[test]
    fn the_game_filter_keeps_tasks_without_a_game() {
        let mine = task(
            1,
            TaskMeta {
                game: "two-up".into(),
                milestone: "P1 M2".into(),
                ..TaskMeta::default()
            },
        );
        let other = task(
            2,
            TaskMeta {
                game: "sky-pool".into(),
                ..TaskMeta::default()
            },
        );
        let loose = task(3, TaskMeta::default());
        let filter = Filter::default();
        let keeps = |filter: &Filter, t: &Task| {
            filter.keeps(t, &haystack(t), &Query::parse(&filter.text), Some("two-up"))
        };
        assert!(keeps(&filter, &mine));
        assert!(!keeps(&filter, &other));
        assert!(keeps(&filter, &loose));
        let all = Filter {
            game: GameFilter::All,
            ..Filter::default()
        };
        assert!(keeps(&all, &other));
        let milestone = Filter {
            milestone: Some("P1 M2".into()),
            ..Filter::default()
        };
        assert!(keeps(&milestone, &mine) && !keeps(&milestone, &loose));
        assert!(!filter.is_set() && all.is_set());
        let by_number = Filter {
            text: "#2".into(),
            ..Filter::default()
        };
        assert!(keeps(&by_number, &other), "a number shows any game's task");
        let facets = Facets::of(&[mine, other, loose], &["two-up".into()]);
        assert_eq!(facets.games, ["sky-pool", "two-up"]);
        assert_eq!(facets.milestones, ["P1 M2"]);
    }

    #[test]
    fn named_and_failing_work_comes_first() {
        let people = People {
            roles: [("art-lead".to_string(), vec!["Jo".to_string()])].into(),
            areas: vec![ProtectedArea {
                path: "art/goldens/**".into(),
                owners: vec!["art-lead".into()],
                why: "Goldens".into(),
            }],
            problems: Vec::new(),
        };
        let plain = task(1, TaskMeta::default());
        let mut failing = task(2, TaskMeta::default());
        failing.checks.push(Check {
            name: "gate".into(),
            outcome: CheckOutcome::Fail,
            ..Check::default()
        });
        let golden = task(
            3,
            TaskMeta {
                write_set: vec!["art/goldens/a.png".into()],
                milestone: "P1 M2".into(),
                ..TaskMeta::default()
            },
        );
        let urgent = task(
            4,
            TaskMeta {
                priority: Priority::Urgent,
                ..TaskMeta::default()
            },
        );
        let tasks = [plain, failing, golden, urgent];
        let standings: Vec<Standing> = tasks
            .iter()
            .map(|t| Standing::of(t, &people, &[], "Ollie"))
            .collect();
        assert!(standings[2].protected && standings[2].refused.is_some());
        assert_eq!(standings[2].approvers(&tasks[2]), "art-lead");
        assert_eq!(standings[1].checks_summary(), "1 fail");
        let items: Vec<(&Task, &Standing)> = tasks.iter().zip(&standings).collect();
        let groups = group(&items, GroupBy::Approver);
        assert_eq!(groups[0].name, "art-lead");
        assert_eq!(groups[1].ids, [2, 4, 1]);
        let groups = group(&items, GroupBy::Intent);
        assert_eq!(groups[0].name, "P1 M2");
        assert_eq!(groups[1].name, "No milestone");
    }

    #[test]
    fn touched_files_follow_the_write_set() {
        let t = task(
            1,
            TaskMeta {
                write_set: vec!["art/sprites/*.png".into()],
                ..TaskMeta::default()
            },
        );
        let change = |path: &str| ChangedFile {
            code: " M".into(),
            path: path.into(),
            from: None,
        };
        let files = [change("art/sprites/a.png"), change("src/lib.rs")];
        assert_eq!(touched(&t, &files), ["art/sprites/a.png"]);
    }

    #[test]
    fn the_plan_round_trips_and_clears() {
        let mut t = task(
            5,
            TaskMeta {
                milestone: "P1 M1".into(),
                labels: vec!["art".into()],
                ..TaskMeta::default()
            },
        );
        let mut draft = PlanDraft::of(&t);
        assert!(draft.changes(&t).unwrap().is_empty());
        draft.milestone = " ".into();
        draft.labels = "art, sound".into();
        draft.depends_on = "#2, 3".into();
        draft.priority = Priority::High;
        let map = draft.changes(&t).unwrap();
        assert_eq!(map["milestone"], Value::Null);
        assert_eq!(map["labels"], serde_json::json!(["art", "sound"]));
        assert_eq!(map["depends_on"], serde_json::json!([2, 3]));
        assert_eq!(map["priority"], "high");
        draft.depends_on = "#5".into();
        assert!(draft.changes(&t).is_err(), "not on itself");
        draft.depends_on = "twelve".into();
        assert!(draft.changes(&t).unwrap_err().contains("twelve"));
        t.meta.depends_on = vec![7];
        assert_eq!(PlanDraft::of(&t).depends_on, "#7");
        assert_eq!(ids("#1 2,#3").unwrap(), [1, 2, 3]);
    }
}
