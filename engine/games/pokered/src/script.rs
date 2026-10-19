//! Map scripts: the story as data. Each map's scripts are a RON file under `scripts/` (built
//! into the game), in our own format: what runs when the player enters the map, steps on
//! certain cells, or talks to someone or reads something (by the map's text constant), as a
//! list of [`Step`]s. Steps show the pack's texts by label (never text of the original's), set
//! and test event flags, show and hide people, walk them along paths, start battles, give
//! items and creatures, heal, warp, and play music. Later towns and gyms are more files of the
//! same kind.
//!
//! Flags are strings: the pack's `EVENT_...` constants (checked against `story.ron` by a test)
//! and a few of the game's own, such as `STARTER_BULBASAUR`.

use std::collections::{BTreeMap, HashMap};

use euc_gameplay::grid::Dir4;
use serde::{Deserialize, Serialize};

/// Who a step moves or turns: the player, or a person on the current map by their object
/// constant (`OAKSLAB_RIVAL`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Who {
    Player,
    Obj(String),
}

/// A test on the game's state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cond {
    /// An event flag is set.
    Flag(String),
    Not(Box<Cond>),
    /// Every one holds (true when empty).
    All(Vec<Cond>),
    /// At least one holds.
    Any(Vec<Cond>),
    /// The bag holds the item.
    Item(String),
    /// The party has a creature.
    HasMon,
    /// The player stands on this cell.
    At(i32, i32),
    /// The player faces this way.
    Facing(Dir4),
    /// The badge is won.
    Badge(String),
}

impl Default for Cond {
    fn default() -> Self {
        Cond::All(Vec::new())
    }
}

/// What a condition can ask of the game.
pub trait Facts {
    fn flag(&self, flag: &str) -> bool;
    fn has_item(&self, item: &str) -> bool;
    fn has_mon(&self) -> bool;
    fn player_at(&self) -> (i32, i32);
    fn player_facing(&self) -> Dir4;
    fn has_badge(&self, badge: &str) -> bool;
}

impl Cond {
    /// Whether the condition holds.
    pub fn holds(&self, f: &impl Facts) -> bool {
        match self {
            Cond::Flag(name) => f.flag(name),
            Cond::Not(c) => !c.holds(f),
            Cond::All(cs) => cs.iter().all(|c| c.holds(f)),
            Cond::Any(cs) => cs.iter().any(|c| c.holds(f)),
            Cond::Item(item) => f.has_item(item),
            Cond::HasMon => f.has_mon(),
            Cond::At(x, y) => f.player_at() == (*x, *y),
            Cond::Facing(d) => f.player_facing() == *d,
            Cond::Badge(b) => f.has_badge(b),
        }
    }

    /// Every flag it reads.
    pub fn flags(&self, out: &mut Vec<String>) {
        match self {
            Cond::Flag(name) => out.push(name.clone()),
            Cond::Not(c) => c.flags(out),
            Cond::All(cs) | Cond::Any(cs) => cs.iter().for_each(|c| c.flags(out)),
            _ => {}
        }
    }
}

/// A battle a script starts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fight {
    /// The trainer class, such as `RIVAL1` or `BROCK`.
    pub class: String,
    /// The party (from 1), unless a flag in `party_if` picks another.
    #[serde(default)]
    pub party: u32,
    /// The first of these whose flag is set picks the party: how the rival's party follows
    /// the starter he took.
    #[serde(default)]
    pub party_if: Vec<(String, u32)>,
    /// What they say when beaten, and when the player loses (text labels).
    #[serde(default)]
    pub end_text: Option<String>,
    #[serde(default)]
    pub win_text: Option<String>,
    /// A flag set when the player wins.
    #[serde(default)]
    pub event: Option<String>,
    /// The story goes on when the player loses (healed, no blacking out); otherwise a lost
    /// battle stops the script.
    #[serde(default)]
    pub lose_ok: bool,
    /// The object fought, recorded as beaten.
    #[serde(default)]
    pub object: Option<String>,
}

/// One thing a script does. Steps run in order; text, questions, walks, waits and battles
/// finish before the next step starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    /// Shows a text from the pack, by label.
    Text(String),
    /// Shows a text from the pack with placeholders filled: each pair is a placeholder
    /// (`STRING`) and a species or item constant (shown by its name) or plain words.
    TextWith(String, Vec<(String, String)>),
    /// Shows a line in the game's own words; `\n` starts the next row. `{PLAYER}` and
    /// `{RIVAL}` are filled in.
    Line(String),
    /// Asks yes or no (after the text before it) and runs one list or the other.
    Ask {
        #[serde(default)]
        yes: Vec<Step>,
        #[serde(default)]
        no: Vec<Step>,
    },
    /// Runs `then` when the condition holds, `otherwise` when it does not.
    If {
        when: Cond,
        #[serde(default)]
        then: Vec<Step>,
        #[serde(default)]
        otherwise: Vec<Step>,
    },
    Set(String),
    Clear(String),
    /// Shows or hides a person on the current map, for good (until another script).
    Show(String),
    Hide(String),
    /// The same on another map, by map name.
    ShowOn(String, String),
    HideOn(String, String),
    /// Walks someone along a path and waits for them.
    Walk(Who, Vec<Dir4>),
    /// Walks several along their paths at once and waits for them all.
    WalkTogether(Vec<(Who, Vec<Dir4>)>),
    /// Someone walks the way they find to a cell with the player following one step behind
    /// (the player first walks up to them).
    LeadTo(Who, (i32, i32)),
    /// Puts someone on a cell at once, facing a way (before showing them, say).
    Place(Who, (i32, i32), Dir4),
    /// Someone walks the path they find to a cell.
    WalkTo(Who, (i32, i32)),
    /// Someone walks up to the player and they face each other.
    Approach(Who),
    Face(Who, Dir4),
    /// The player and someone face each other.
    FaceEachOther(Who),
    /// A bubble over someone's head (`shock`, `question` or `happy`) for a moment.
    Emote(Who, String),
    GiveItem(String, u32),
    TakeItem(String, u32),
    GiveMoney(u32),
    /// Gives a creature at a level.
    GiveMon(String, u32),
    Battle(Fight),
    /// Heals the party at once.
    Heal,
    /// The healing at a centre: the nurse's welcome, the question, the machine and its
    /// jingle, and the farewell; the centre's town becomes where a blackout returns to.
    Nurse,
    /// A shop selling these items.
    Mart(Vec<String>),
    /// Turns on a PC.
    Pc,
    /// To a map and cell, facing a way.
    Warp(String, (i32, i32), Dir4),
    /// Plays a song by name (until the map's own comes back with `MapMusic`).
    Music(String),
    MapMusic,
    Sfx(String),
    Jingle(String),
    /// Waits this many ticks.
    Wait(u32),
    /// Records a badge.
    Badge(String),
    /// Runs another script of the same map by name.
    Call(String),
    /// Ends the script.
    Stop,
}

/// A script that runs when the player steps onto one of `cells` while `when` holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellTrigger {
    pub cells: Vec<(i32, i32)>,
    #[serde(default)]
    pub when: Cond,
    pub run: Vec<Step>,
}

/// A script that runs as the player enters the map while `when` holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnterRule {
    #[serde(default)]
    pub when: Cond,
    pub run: Vec<Step>,
}

/// One map's scripts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapScripts {
    /// The map's name, such as `PalletTown`.
    pub map: String,
    #[serde(default)]
    pub enter: Vec<EnterRule>,
    #[serde(default)]
    pub cells: Vec<CellTrigger>,
    /// What talking to a person or reading a sign runs, by its text constant
    /// (`TEXT_OAKSLAB_OAK1`). It takes the place of what the pack says they say.
    #[serde(default)]
    pub talk: BTreeMap<String, Vec<Step>>,
    /// Named scripts for `Call`.
    #[serde(default)]
    pub scripts: BTreeMap<String, Vec<Step>>,
}

/// The game's script files, built in.
const FILES: [(&str, &str); 9] = [
    ("RedsHouse1F", include_str!("../scripts/RedsHouse1F.ron")),
    ("PalletTown", include_str!("../scripts/PalletTown.ron")),
    ("OaksLab", include_str!("../scripts/OaksLab.ron")),
    ("Route1", include_str!("../scripts/Route1.ron")),
    ("ViridianCity", include_str!("../scripts/ViridianCity.ron")),
    ("ViridianMart", include_str!("../scripts/ViridianMart.ron")),
    ("Route22", include_str!("../scripts/Route22.ron")),
    ("PewterCity", include_str!("../scripts/PewterCity.ron")),
    ("PewterGym", include_str!("../scripts/PewterGym.ron")),
];

/// Every map's scripts.
#[derive(Clone, Debug, Default)]
pub struct Scripts {
    pub maps: HashMap<String, MapScripts>,
}

/// Reads one script file.
pub fn parse(text: &str) -> Result<MapScripts, String> {
    ron::Options::default()
        .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
        .from_str(text)
        .map_err(|e| e.to_string())
}

impl Scripts {
    /// The game's own scripts.
    pub fn builtin() -> Result<Self, String> {
        let mut maps = HashMap::new();
        for (name, text) in FILES {
            let s = parse(text).map_err(|e| format!("scripts/{name}.ron: {e}"))?;
            if s.map != name {
                return Err(format!("scripts/{name}.ron is for {}", s.map));
            }
            maps.insert(s.map.clone(), s);
        }
        Ok(Self { maps })
    }

    pub fn map(&self, name: &str) -> Option<&MapScripts> {
        self.maps.get(name)
    }

    /// Every text label, flag and object the scripts name, for checking them against a pack:
    /// (map, kind, name) with kind `text`, `flag`, `object`, `map`, `item`, `species`, `class`.
    pub fn references(&self) -> Vec<(String, &'static str, String)> {
        let mut out = Vec::new();
        for s in self.maps.values() {
            let mut all: Vec<&Step> = Vec::new();
            let mut conds: Vec<&Cond> = Vec::new();
            for r in &s.enter {
                conds.push(&r.when);
                all.extend(r.run.iter());
            }
            for t in &s.cells {
                conds.push(&t.when);
                all.extend(t.run.iter());
            }
            for steps in s.talk.values().chain(s.scripts.values()) {
                all.extend(steps.iter());
            }
            let mut i = 0;
            while i < all.len() {
                let step = all[i];
                i += 1;
                let mut push = |kind: &'static str, name: &str| {
                    out.push((s.map.clone(), kind, name.to_string()))
                };
                let who = |w: &Who, push: &mut dyn FnMut(&'static str, &str)| {
                    if let Who::Obj(o) = w {
                        push("object", o)
                    }
                };
                match step {
                    Step::Text(l) | Step::TextWith(l, _) => push("text", l),
                    Step::Ask { yes, no } => {
                        all.extend(yes.iter());
                        all.extend(no.iter());
                    }
                    Step::If {
                        when,
                        then,
                        otherwise,
                    } => {
                        conds.push(when);
                        all.extend(then.iter());
                        all.extend(otherwise.iter());
                    }
                    Step::Set(f) | Step::Clear(f) => push("flag", f),
                    Step::Show(o) | Step::Hide(o) => push("object", o),
                    Step::ShowOn(m, o) | Step::HideOn(m, o) => {
                        push("map", m);
                        push("object-on", &format!("{m}/{o}"));
                    }
                    Step::Walk(w, _)
                    | Step::LeadTo(w, _)
                    | Step::Place(w, _, _)
                    | Step::WalkTo(w, _)
                    | Step::Approach(w)
                    | Step::Face(w, _)
                    | Step::FaceEachOther(w)
                    | Step::Emote(w, _) => who(w, &mut push),
                    Step::WalkTogether(list) => {
                        for (w, _) in list {
                            who(w, &mut push);
                        }
                    }
                    Step::GiveItem(it, _) | Step::TakeItem(it, _) => push("item", it),
                    Step::Mart(items) => items.iter().for_each(|it| push("item", it)),
                    Step::GiveMon(sp, _) => push("species", sp),
                    Step::Battle(f) => {
                        push("class", &f.class);
                        for l in f.end_text.iter().chain(f.win_text.iter()) {
                            push("text", l);
                        }
                        for (flag, _) in &f.party_if {
                            push("flag", flag);
                        }
                        if let Some(e) = &f.event {
                            push("flag", e);
                        }
                        if let Some(o) = &f.object {
                            push("object", o);
                        }
                    }
                    Step::Warp(m, _, _) => push("map", m),
                    Step::Call(name) => {
                        if !s.scripts.contains_key(name) {
                            push("script", name);
                        }
                    }
                    _ => {}
                }
            }
            let mut flags = Vec::new();
            for c in conds {
                c.flags(&mut flags);
            }
            for f in flags {
                out.push((s.map.clone(), "flag", f));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct World {
        flags: Vec<&'static str>,
        at: (i32, i32),
    }

    impl Facts for World {
        fn flag(&self, flag: &str) -> bool {
            self.flags.contains(&flag)
        }
        fn has_item(&self, item: &str) -> bool {
            item == "POTION"
        }
        fn has_mon(&self) -> bool {
            true
        }
        fn player_at(&self) -> (i32, i32) {
            self.at
        }
        fn player_facing(&self) -> Dir4 {
            Dir4::Up
        }
        fn has_badge(&self, _: &str) -> bool {
            false
        }
    }

    #[test]
    fn conditions_combine() {
        let w = World {
            flags: vec!["EVENT_GOT_STARTER"],
            at: (3, 4),
        };
        assert!(Cond::default().holds(&w));
        assert!(Cond::Flag("EVENT_GOT_STARTER".into()).holds(&w));
        assert!(!Cond::Not(Box::new(Cond::Flag("EVENT_GOT_STARTER".into()))).holds(&w));
        assert!(Cond::All(vec![Cond::Item("POTION".into()), Cond::At(3, 4)]).holds(&w));
        assert!(!Cond::All(vec![Cond::Item("ANTIDOTE".into()), Cond::At(3, 4)]).holds(&w));
        assert!(Cond::Any(vec![
            Cond::Badge("BOULDERBADGE".into()),
            Cond::Facing(Dir4::Up)
        ])
        .holds(&w));
        assert!(!Cond::Any(vec![]).holds(&w));
    }

    #[test]
    fn a_script_file_reads_with_conditions_paths_and_battles() {
        let text = r#"(
            map: "Test",
            cells: [(cells: [(1, 2)], when: Not(Flag("EVENT_X")), run: [
                Emote(Obj("TEST_RIVAL"), "shock"),
                Walk(Obj("TEST_RIVAL"), [Down, Down]),
                Battle((class: "RIVAL1", party_if: [("STARTER_SQUIRTLE", 1)], end_text: "_A", lose_ok: true)),
                Set("EVENT_X"),
            ])],
            talk: {"TEXT_TEST_SIGN": [Text("_B"), Ask(yes: [Heal], no: [])]},
        )"#;
        let s = parse(text).unwrap();
        assert_eq!(s.cells[0].cells, vec![(1, 2)]);
        match &s.cells[0].run[2] {
            Step::Battle(f) => {
                assert_eq!(f.end_text.as_deref(), Some("_A"));
                assert!(f.lose_ok);
                assert_eq!(f.party, 0);
            }
            other => panic!("{other:?}"),
        }
        let scripts = Scripts {
            maps: HashMap::from([("Test".to_string(), s)]),
        };
        let refs = scripts.references();
        for (kind, name) in [
            ("text", "_A"),
            ("text", "_B"),
            ("flag", "EVENT_X"),
            ("flag", "STARTER_SQUIRTLE"),
            ("object", "TEST_RIVAL"),
            ("class", "RIVAL1"),
        ] {
            assert!(
                refs.iter().any(|(_, k, n)| *k == kind && n == name),
                "{kind} {name}: {refs:?}"
            );
        }
    }

    #[test]
    fn the_built_in_scripts_read() {
        let s = Scripts::builtin().unwrap();
        assert!(s.map("PalletTown").is_some());
        assert!(s.map("PewterGym").is_some());
        // Every Call names a script that exists.
        assert!(
            !s.references().iter().any(|(_, k, _)| *k == "script"),
            "{:?}",
            s.references()
                .iter()
                .filter(|(_, k, _)| *k == "script")
                .collect::<Vec<_>>()
        );
    }
}
