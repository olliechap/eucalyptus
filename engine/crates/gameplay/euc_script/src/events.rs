//! Event dispatch for graph modules (SCRIPT-28): the host's table of event names, the events
//! it queues, and each module's index from an event to the entries that take it.
//!
//! Names get dense ids the first time a loaded program names them (an entry's trigger or
//! custom name, or a name the program emits); the table never shrinks, so an id always means
//! one name. A queued event carries the id, so a graph that emits an event and a host that
//! raises a name some program knows allocate nothing. A name no program knew when it was
//! raised is kept as text (in one buffer the host reuses, emptied whenever the queue is) and
//! looked up again when it runs, so an event raised before the graph that takes it is loaded
//! still reaches it.

use std::collections::BTreeMap;
use std::hash::{BuildHasherDefault, Hasher};

use euc_ecs::Entity;

use crate::interp::ScriptEvent;
use crate::ir::{EntryEvent, GraphProgram};

/// FNV-1a: a fixed hash, so the name table looks names up the same way on every run (it is
/// never iterated).
#[derive(Default)]
pub(crate) struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut hash = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = hash;
    }
}

/// Lookup only, never iterated, with a fixed hasher.
#[allow(clippy::disallowed_types)]
type NameMap = std::collections::HashMap<Box<str>, u32, BuildHasherDefault<Fnv>>;

/// Every event name a loaded program has named, each with a dense id.
#[derive(Debug, Default)]
pub(crate) struct EventNames {
    ids: NameMap,
    /// The text of queued names no program knew when they were raised.
    text: String,
}

impl EventNames {
    pub(crate) fn get(&self, name: &str) -> Option<u32> {
        self.ids.get(name).copied()
    }

    fn intern(&mut self, name: &str) -> u32 {
        if let Some(id) = self.get(name) {
            return id;
        }
        let id = self.ids.len() as u32;
        self.ids.insert(name.into(), id);
        id
    }

    /// A raised name: its id when a program knows it, else its place in the text buffer.
    fn name(&mut self, name: &str) -> EventName {
        if let Some(id) = self.get(name) {
            return EventName::Id(id);
        }
        let start = self.text.len() as u32;
        self.text.push_str(name);
        EventName::Text {
            start,
            len: name.len() as u32,
            known: self.ids.len() as u32,
        }
    }

    /// Empties the text buffer; only when no queued event refers to it.
    pub(crate) fn clear_text(&mut self) {
        self.text.clear();
    }

    /// `event` as the host queues it.
    pub(crate) fn queued(&mut self, event: ScriptEvent) -> Queued {
        match event {
            ScriptEvent::TriggerEnter { trigger, other } => Queued {
                kind: EventKind::Enter,
                name: self.name(&trigger),
                other,
            },
            ScriptEvent::TriggerExit { trigger, other } => Queued {
                kind: EventKind::Exit,
                name: self.name(&trigger),
                other,
            },
            ScriptEvent::Custom(name) => Queued {
                kind: EventKind::Custom,
                name: self.name(&name),
                other: None,
            },
        }
    }

    /// A trigger or custom event by borrowed name.
    pub(crate) fn queued_named(
        &mut self,
        kind: EventKind,
        name: &str,
        other: Option<Entity>,
    ) -> Queued {
        Queued {
            kind,
            name: self.name(name),
            other,
        }
    }

    /// The id of a queued event's name, if a program knows it now.
    pub(crate) fn id_of(&self, name: &EventName) -> Option<u32> {
        match name {
            EventName::Id(id) => Some(*id),
            // No name was added since it was raised: still unknown.
            EventName::Text { known, .. } if *known as usize == self.ids.len() => None,
            EventName::Text { start, len, .. } => self
                .text
                .get(*start as usize..(*start + *len) as usize)
                .and_then(|text| self.get(text)),
        }
    }
}

/// What kind of event a queued event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventKind {
    Enter,
    Exit,
    Custom,
}

/// A queued event's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventName {
    Id(u32),
    /// A name no loaded program knew when it was raised, in [`EventNames`]' text buffer, with
    /// how many names the table held then.
    Text {
        start: u32,
        len: u32,
        known: u32,
    },
}

/// An event waiting in the host's queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Queued {
    pub kind: EventKind,
    pub name: EventName,
    pub other: Option<Entity>,
}

impl Queued {
    /// A custom event a graph raised, by name id.
    pub(crate) fn custom(id: u32) -> Self {
        Self {
            kind: EventKind::Custom,
            name: EventName::Id(id),
            other: None,
        }
    }
}

/// A run of entry indices in [`EntryIndex::entries`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Span {
    start: u32,
    end: u32,
}

impl Span {
    pub(crate) fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub(crate) fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// One module's entries by event, built from its program against the host's names: what runs
/// for an event is a lookup, not a scan of every entry.
#[derive(Debug, Default)]
pub(crate) struct EntryIndex {
    /// Entry indices, in entry order within each span.
    pub entries: Vec<u32>,
    pub begin: Span,
    pub tick: Span,
    /// By name id, sorted.
    custom: Vec<(u32, Span)>,
    /// Per trigger name a program names: the entries for that name and the any-trigger ones.
    enter: Vec<(u32, Span)>,
    /// The any-trigger entries, for every other name.
    enter_any: Span,
    exit: Vec<(u32, Span)>,
    exit_any: Span,
    /// The id of each of the program's [`GraphProgram::event_names`], for `Frame::emit`.
    pub emits: Vec<u32>,
}

impl EntryIndex {
    /// The index of `program`'s entries, naming its event names in `names`.
    pub(crate) fn build(program: &GraphProgram, names: &mut EventNames) -> Self {
        let mut index = EntryIndex {
            emits: program
                .event_names
                .iter()
                .map(|n| names.intern(n))
                .collect(),
            ..EntryIndex::default()
        };
        let span = |entries: &mut Vec<u32>, keep: &dyn Fn(&EntryEvent) -> bool| {
            let start = entries.len() as u32;
            for (i, entry) in program.entries.iter().enumerate() {
                if keep(&entry.event) {
                    entries.push(i as u32);
                }
            }
            Span {
                start,
                end: entries.len() as u32,
            }
        };
        let mut entries = Vec::new();
        index.begin = span(&mut entries, &|e| *e == EntryEvent::BeginPlay);
        index.tick = span(&mut entries, &|e| *e == EntryEvent::Tick);
        // Names in id order, so lookups can search.
        let mut custom = BTreeMap::new();
        let mut enter = BTreeMap::new();
        let mut exit = BTreeMap::new();
        for entry in &program.entries {
            match &entry.event {
                EntryEvent::Custom { name } => {
                    custom.insert(names.intern(name), name.as_str());
                }
                EntryEvent::TriggerEnter {
                    trigger: Some(name),
                } => {
                    enter.insert(names.intern(name), name.as_str());
                }
                EntryEvent::TriggerExit {
                    trigger: Some(name),
                } => {
                    exit.insert(names.intern(name), name.as_str());
                }
                _ => {}
            }
        }
        for (id, name) in custom {
            let s = span(
                &mut entries,
                &|e| matches!(e, EntryEvent::Custom { name: want } if want == name),
            );
            index.custom.push((id, s));
        }
        for (id, name) in enter {
            let s = span(
                &mut entries,
                &|e| matches!(e, EntryEvent::TriggerEnter { trigger } if trigger.as_deref().is_none_or(|w| w == name)),
            );
            index.enter.push((id, s));
        }
        index.enter_any = span(&mut entries, &|e| {
            matches!(e, EntryEvent::TriggerEnter { trigger: None })
        });
        for (id, name) in exit {
            let s = span(
                &mut entries,
                &|e| matches!(e, EntryEvent::TriggerExit { trigger } if trigger.as_deref().is_none_or(|w| w == name)),
            );
            index.exit.push((id, s));
        }
        index.exit_any = span(&mut entries, &|e| {
            matches!(e, EntryEvent::TriggerExit { trigger: None })
        });
        index.entries = entries;
        index
    }

    /// The entries an event of `kind` named `id` (`None`: a name no program knows) runs.
    pub(crate) fn for_event(&self, kind: EventKind, id: Option<u32>) -> Span {
        let find = |list: &[(u32, Span)], fallback: Span| match id {
            Some(id) => list
                .binary_search_by_key(&id, |(n, _)| *n)
                .map_or(fallback, |at| list[at].1),
            None => fallback,
        };
        match kind {
            EventKind::Custom => find(&self.custom, Span::default()),
            EventKind::Enter => find(&self.enter, self.enter_any),
            EventKind::Exit => find(&self.exit, self.exit_any),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiled::GraphLayout;
    use crate::ir::BlockId;

    fn program() -> GraphProgram {
        GraphLayout::new(0, 1, 0)
            .events(&["ping"])
            .entry(
                1,
                EntryEvent::TriggerEnter { trigger: None },
                Some(BlockId(0)),
                &[],
            )
            .entry(
                2,
                EntryEvent::Custom { name: "go".into() },
                Some(BlockId(0)),
                &[],
            )
            .entry(
                3,
                EntryEvent::TriggerEnter {
                    trigger: Some("door".into()),
                },
                Some(BlockId(0)),
                &[],
            )
            .entry(4, EntryEvent::Tick, Some(BlockId(0)), &[])
            .entry(
                5,
                EntryEvent::Custom { name: "go".into() },
                Some(BlockId(0)),
                &[],
            )
            .block(1)
            .into_program()
    }

    fn list(index: &EntryIndex, span: Span) -> Vec<u32> {
        index.entries[span.range()].to_vec()
    }

    #[test]
    fn entries_by_event_in_entry_order() {
        let mut names = EventNames::default();
        let index = EntryIndex::build(&program(), &mut names);
        let go = names.get("go");
        let door = names.get("door");
        assert_eq!(list(&index, index.tick), [3]);
        assert!(index.begin.is_empty());
        assert_eq!(list(&index, index.for_event(EventKind::Custom, go)), [1, 4]);
        // A named trigger runs its own entries and the any-trigger ones, in entry order.
        assert_eq!(
            list(&index, index.for_event(EventKind::Enter, door)),
            [0, 2]
        );
        assert_eq!(list(&index, index.for_event(EventKind::Enter, None)), [0]);
        assert_eq!(
            list(&index, index.for_event(EventKind::Enter, names.get("ping"))),
            [0]
        );
        assert!(index.for_event(EventKind::Exit, door).is_empty());
        assert!(index.for_event(EventKind::Custom, None).is_empty());
        assert_eq!(index.emits, [names.get("ping").unwrap()]);
    }

    #[test]
    fn names_raised_before_a_program_knows_them_are_text() {
        let mut names = EventNames::default();
        let early = names.queued_named(EventKind::Custom, "go", None);
        assert_eq!(
            early.name,
            EventName::Text {
                start: 0,
                len: 2,
                known: 0
            }
        );
        assert_eq!(names.id_of(&early.name), None);
        EntryIndex::build(&program(), &mut names);
        // Looked up again when it runs.
        assert_eq!(names.id_of(&early.name), names.get("go"));
        let late = names.queued(ScriptEvent::Custom("go".into()));
        assert_eq!(late.name, EventName::Id(names.get("go").unwrap()));
    }
}
