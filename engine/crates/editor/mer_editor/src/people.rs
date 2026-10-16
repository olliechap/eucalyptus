//! Who may approve what: the project's roles (`agents/people.ron`) and protected areas
//! (`agents/protected-areas.ron`), both committed with the project so the whole team shares
//! them. agent-orchestration's approval gates name the same roles.
//!
//! ```ron
//! // agents/people.ron
//! (roles: { "network-lead": ["Sam"], "art-lead": ["Ollie", "Jo"] })
//! // agents/protected-areas.ron
//! (areas: [(path: "engine/crates/core/mer_memory/**", owners: ["architect"], why: "Allocator")])
//! ```
//!
//! A person's name comes from the studio's preferences. Nothing here is a login: the files
//! keep honest people from approving what is not theirs to approve, and every approval is
//! written under the name of the person who made it.

use std::collections::BTreeMap;
use std::path::Path;

use mer_agents::{Risk, Task};
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct People {
    /// Role name to the people in it.
    pub roles: BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    pub areas: Vec<ProtectedArea>,
    /// Why a file did not load, to show in Settings.
    #[serde(skip)]
    pub problems: Vec<String>,
}

/// A part of the project only certain roles may approve changes to.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProtectedArea {
    /// A path relative to the project root. `*` matches within a folder, `**` across folders.
    pub path: String,
    /// Roles, or people's names, who may approve a change here.
    pub owners: Vec<String>,
    pub why: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AreasFile {
    areas: Vec<ProtectedArea>,
}

impl People {
    pub const ROLES: &'static str = "agents/people.ron";
    pub const AREAS: &'static str = "agents/protected-areas.ron";

    pub fn load(root: &Path) -> Self {
        let mut problems = Vec::new();
        let mut read = |file: &str| -> Option<String> {
            match std::fs::read_to_string(root.join(file)) {
                Ok(text) => Some(text),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(err) => {
                    problems.push(format!("{file}: {err}"));
                    None
                }
            }
        };
        let roles_text = read(Self::ROLES);
        let areas_text = read(Self::AREAS);
        let mut people = match roles_text.map(|text| ron::from_str::<People>(&text)) {
            Some(Ok(people)) => people,
            Some(Err(err)) => {
                problems.push(format!("{}: {err}", Self::ROLES));
                People::default()
            }
            None => People::default(),
        };
        match areas_text.map(|text| ron::from_str::<AreasFile>(&text)) {
            Some(Ok(file)) => people.areas = file.areas,
            Some(Err(err)) => problems.push(format!("{}: {err}", Self::AREAS)),
            None => {}
        }
        people.problems = problems;
        people
    }

    /// The roles `name` holds.
    pub fn roles_of(&self, name: &str) -> Vec<&str> {
        self.roles
            .iter()
            .filter(|(_, people)| people.iter().any(|person| same(person, name)))
            .map(|(role, _)| role.as_str())
            .collect()
    }

    /// The people an approver entry names: the role's members, or the name itself.
    pub fn members(&self, approver: &str) -> Vec<String> {
        match self.roles.get(approver) {
            Some(people) => people.clone(),
            None => vec![approver.to_string()],
        }
    }

    /// True when `approver` is a role nobody holds: declared with no people, or a protected
    /// area's owner that `agents/people.ron` does not declare.
    pub fn unassigned(&self, approver: &str) -> bool {
        match self.roles.get(approver) {
            Some(people) => people.is_empty(),
            None => self
                .areas
                .iter()
                .any(|area| area.owners.iter().any(|owner| owner == approver)),
        }
    }

    /// The protected area `path` falls in, when it falls in one.
    pub fn protected(&self, path: &str) -> Option<&ProtectedArea> {
        self.areas.iter().find(|area| glob(&area.path, path))
    }

    /// Who must approve `task`: its own approvers, then the owners of any protected area its
    /// files touch. Empty when any person may.
    pub fn required(&self, task: &Task, files: &[String]) -> Vec<String> {
        let mut needed = task.meta.approvers.clone();
        for file in files.iter().chain(&task.meta.write_set) {
            if let Some(area) = self.protected(file) {
                for owner in &area.owners {
                    if !needed.contains(owner) {
                        needed.push(owner.clone());
                    }
                }
            }
        }
        needed
    }

    /// Whether `person` may approve `task`, and if not, why. `files` are the files its change
    /// touches beyond the task's own write set, such as the uncommitted files in Changes.
    pub fn may_approve(&self, task: &Task, files: &[String], person: &str) -> Result<(), String> {
        let needed = self.required(task, files);
        if person.is_empty() && (!needed.is_empty() || task.meta.risk == Risk::HumanRequired) {
            return Err(
                "This needs a named person. Add your name in Settings, under Studio.".into(),
            );
        }
        if needed.is_empty() {
            return Ok(());
        }
        let allowed = needed
            .iter()
            .any(|approver| self.members(approver).iter().any(|name| same(name, person)));
        // A role nobody holds yet must not lock a small team out of its own work: any named
        // person may approve it until someone takes the role. `unassigned` says so.
        if allowed || needed.iter().all(|approver| self.unassigned(approver)) {
            return Ok(());
        }
        let who: Vec<String> = needed
            .iter()
            .map(|approver| match self.roles.get(approver) {
                Some(people) if !people.is_empty() => {
                    format!("{approver} ({})", people.join(", "))
                }
                Some(_) => format!("{approver} (nobody yet)"),
                None => approver.clone(),
            })
            .collect();
        Err(format!(
            "Only {} can approve this. Roles are in {}.",
            who.join(" or "),
            Self::ROLES
        ))
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// `*` matches within one folder, `**` across folders. A pattern with no wildcard matches the
/// path itself and everything under it.
pub fn glob(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches("./");
    if !pattern.contains('*') {
        let pattern = pattern.trim_end_matches('/');
        return path == pattern || path.starts_with(&format!("{pattern}/"));
    }
    fn walk(pattern: &[u8], path: &[u8]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((b'*', rest)) if rest.first() == Some(&b'*') => {
                let rest = rest[1..].strip_prefix(b"/").unwrap_or(&rest[1..]);
                (0..=path.len()).any(|skip| walk(rest, &path[skip..]))
            }
            Some((b'*', rest)) => (0..=path.len())
                .take_while(|&skip| !path[..skip].contains(&b'/'))
                .any(|skip| walk(rest, &path[skip..])),
            Some((first, rest)) => path.first() == Some(first) && walk(rest, &path[1..]),
        }
    }
    walk(pattern.as_bytes(), path.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_agents::{TaskKind, TaskMeta, TaskState};

    fn task(meta: TaskMeta) -> Task {
        Task {
            id: 1,
            title: "t".into(),
            intent: String::new(),
            kind: TaskKind::Feature,
            state: TaskState::Review,
            created_by: "claude-code".into(),
            created_ms: 0,
            updated_ms: 0,
            meta,
            checks: Vec::new(),
            decisions: Vec::new(),
            runs: Vec::new(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn globs() {
        assert!(glob(
            "engine/crates/core/mer_memory/**",
            "engine/crates/core/mer_memory/src/lib.rs"
        ));
        assert!(glob(
            "engine/crates/*/mer_net_*/**",
            "engine/crates/networking/mer_net_core/a.rs"
        ));
        assert!(!glob(
            "engine/crates/*/mer_net_*/**",
            "engine/crates/networking/x/mer_net_a/a.rs"
        ));
        assert!(glob("verify/gates", "verify/gates/soak.ron"));
        assert!(!glob("verify/gates", "verify/gatesx"));
        assert!(glob("*.toml", "Cargo.toml"));
    }

    #[test]
    fn only_owners_approve_protected_work() {
        let people = People {
            roles: [("network-lead".to_string(), vec!["Sam".to_string()])].into(),
            areas: vec![ProtectedArea {
                path: "engine/crates/networking/**".into(),
                owners: vec!["network-lead".into()],
                why: String::new(),
            }],
            problems: Vec::new(),
        };
        let open = task(TaskMeta::default());
        assert!(people.may_approve(&open, &[], "Ollie").is_ok());
        assert!(
            people.may_approve(&open, &[], "").is_ok(),
            "nothing asks for a name"
        );
        let files = ["engine/crates/networking/mer_net/src/lib.rs".to_string()];
        let refused = people.may_approve(&open, &files, "Ollie").unwrap_err();
        assert!(refused.contains("network-lead (Sam)"), "{refused}");
        assert!(people.may_approve(&open, &files, "sam").is_ok());
        let nobody = People {
            roles: Default::default(),
            ..people.clone()
        };
        assert!(nobody.unassigned("network-lead"));
        assert!(
            nobody.may_approve(&open, &files, "Ollie").is_ok(),
            "a role nobody holds lets any named person approve"
        );
        assert!(nobody.may_approve(&open, &files, "").is_err());
        let named = task(TaskMeta {
            approvers: vec!["Jo".into()],
            ..TaskMeta::default()
        });
        assert!(people.may_approve(&named, &[], "Jo").is_ok());
        assert!(people.may_approve(&named, &[], "").is_err());
        assert_eq!(people.roles_of("SAM"), ["network-lead"]);
    }

    #[test]
    fn reads_the_files() {
        let root = std::env::temp_dir().join(format!("mer_people_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("agents")).unwrap();
        std::fs::write(
            root.join(People::ROLES),
            r#"(roles: { "art-lead": ["Ollie"] })"#,
        )
        .unwrap();
        std::fs::write(
            root.join(People::AREAS),
            r#"(areas: [(path: "art/goldens/**", owners: ["art-lead"], why: "Goldens")])"#,
        )
        .unwrap();
        let people = People::load(&root);
        assert!(people.problems.is_empty(), "{:?}", people.problems);
        assert_eq!(
            people.protected("art/goldens/a.png").unwrap().why,
            "Goldens"
        );
        std::fs::write(root.join(People::ROLES), "(roles: oops)").unwrap();
        assert_eq!(People::load(&root).problems.len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
