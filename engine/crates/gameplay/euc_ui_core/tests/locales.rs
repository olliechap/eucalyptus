//! One language at a time (UI-34, reviews/ui34-ruling.md): `LocaleSet::switch` over cooked
//! tables generated here.

use std::collections::BTreeMap;

use euc_ui_core::{match_locale, LocKey, LocaleSet, StringTable, Strings, UiError};

const SET: &str = r#"(source: "en", locales: [
    (tag: "en", name: "English", strings: 2, bytes: 100),
    (tag: "fr", name: "Français", strings: 1, bytes: 90),
    (tag: "fr_ca", name: "Français (Canada)", strings: 1, bytes: 90),
    (tag: "de", name: "Deutsch", strings: 2, bytes: 100),
])"#;

/// Why a game's read failed.
#[derive(Debug, PartialEq)]
enum Load {
    Ui(UiError),
    Pending,
    Lost,
}

impl From<UiError> for Load {
    fn from(err: UiError) -> Self {
        Load::Ui(err)
    }
}

/// A game's cooked files, and the names asked for.
struct Files {
    files: BTreeMap<String, Vec<u8>>,
    asked: Vec<String>,
}

impl Files {
    fn new() -> Self {
        let tables: [(&str, &[(&str, &str)]); 4] = [
            ("en", &[("t.play", "Play"), ("t.quit", "Quit")]),
            ("fr", &[("t.play", "Jouer")]),
            ("fr-CA", &[("t.quit", "Quitter")]),
            ("de", &[("t.play", "Spielen"), ("t.quit", "Beenden")]),
        ];
        let mut files = BTreeMap::new();
        for (tag, lines) in tables {
            let mut table = StringTable::new(tag);
            for (id, text) in lines {
                table.insert(id, *text).unwrap();
            }
            files.insert(format!("{tag}.mloc"), table.to_mloc(false).unwrap());
        }
        Self {
            files,
            asked: Vec::new(),
        }
    }

    fn switch(&mut self, set: &LocaleSet, s: &mut Strings, wanted: &str) -> Result<bool, Load> {
        self.asked.clear();
        set.switch(s, wanted, &mut |name| {
            self.asked.push(name.to_string());
            self.files.get(name).cloned().ok_or(Load::Lost)
        })
    }
}

fn set() -> LocaleSet {
    LocaleSet::from_ron(SET).unwrap()
}

fn text(s: &Strings, id: &str) -> String {
    s.get(LocKey::from_id(id))
}

/// Everything a switch can change.
fn state(s: &Strings) -> (String, Vec<String>, u64, String, String) {
    (
        s.locale().to_string(),
        s.locales().map(String::from).collect(),
        s.revision(),
        text(s, "t.play"),
        text(s, "t.quit"),
    )
}

#[test]
fn a_locale_set_reads_and_checks_its_list() {
    let set = set();
    assert_eq!(set.source(), "en");
    let tags: Vec<&str> = set.locales().iter().map(|l| l.tag.as_str()).collect();
    assert_eq!(tags, ["en", "fr", "fr-CA", "de"]);
    assert_eq!(set.locales()[3].name, "Deutsch");
    let entry = |tag: &str| format!("(tag: \"{tag}\", name: \"x\", strings: 0, bytes: 0)");
    for (source, tags) in [
        ("en", vec![]),
        ("en", vec!["fr"]),
        ("en", vec!["en", "pt-BR", "pt_br"]),
        ("en", vec!["en", "../../save"]),
        ("", vec!["en"]),
    ] {
        let list: Vec<String> = tags.iter().map(|t| entry(t)).collect();
        let ron = format!("(source: \"{source}\", locales: [{}])", list.join(", "));
        assert!(
            matches!(LocaleSet::from_ron(&ron), Err(UiError::Strings(_))),
            "{ron}"
        );
    }
    assert!(LocaleSet::from_ron("nonsense").is_err());
}

#[test]
fn switch_loads_the_language_and_the_source_only() {
    let (set, mut files, mut s) = (set(), Files::new(), Strings::new());
    assert_eq!(files.switch(&set, &mut s, "de"), Ok(true));
    assert_eq!(files.asked, ["en.mloc", "de.mloc"]);
    assert_eq!(s.locales().collect::<Vec<_>>(), ["de", "en"]);
    assert_eq!((s.locale(), text(&s, "t.play")), ("de", "Spielen".into()));
    // Already there: nothing is read and nothing refreshes.
    let before = state(&s);
    assert_eq!(files.switch(&set, &mut s, "de"), Ok(false));
    assert!(files.asked.is_empty());
    assert_eq!(state(&s), before);
    // The system's languages are matched over the set, not over what is loaded.
    let tags: Vec<&str> = set.locales().iter().map(|l| l.tag.as_str()).collect();
    let wanted = match_locale(&["es", "fr-BE"], &tags).unwrap();
    assert_eq!(files.switch(&set, &mut s, &wanted), Ok(true));
    assert_eq!(files.asked, ["fr.mloc"]);
    assert_eq!(
        (s.locale(), text(&s, "t.play")),
        ("fr-BE", "Jouer".to_string())
    );
}

#[test]
fn switch_unloads_the_old_language() {
    let (set, mut files, mut s) = (set(), Files::new(), Strings::new());
    files.switch(&set, &mut s, "de").unwrap();
    let revision = s.revision();
    assert_eq!(files.switch(&set, &mut s, "fr"), Ok(true));
    assert!(s.revision() > revision);
    assert_eq!(s.locales().collect::<Vec<_>>(), ["en", "fr"]);
    // Empty is the source, which was loaded all along.
    assert_eq!(files.switch(&set, &mut s, ""), Ok(true));
    assert!(files.asked.is_empty());
    assert_eq!(s.locales().collect::<Vec<_>>(), ["en"]);
    assert_eq!((s.locale(), text(&s, "t.quit")), ("en", "Quit".to_string()));
    // A table the game added itself is not the set's to unload, and the source is the fallback
    // even when another table came first.
    let mut s = Strings::new();
    let mut own = StringTable::new("es");
    own.insert("t.play", "Jugar").unwrap();
    s.add(own);
    files.switch(&set, &mut s, "de").unwrap();
    files.switch(&set, &mut s, "fr").unwrap();
    assert_eq!(s.locales().collect::<Vec<_>>(), ["en", "es", "fr"]);
    assert_eq!(text(&s, "t.quit"), "Quit");
}

#[test]
fn a_failed_or_pending_read_changes_nothing() {
    let (set, mut files, mut s) = (set(), Files::new(), Strings::new());
    // From nothing: the source arrives, the language does not.
    let empty = state(&s);
    let mut asked = Vec::new();
    let pending = set.switch(&mut s, "de", &mut |name| {
        asked.push(name.to_string());
        match name {
            "en.mloc" => Err(Load::Pending),
            _ => Ok(files.files[name].clone()),
        }
    });
    assert_eq!(pending, Err(Load::Pending));
    assert_eq!(asked, ["en.mloc", "de.mloc"], "both fetches start at once");
    assert_eq!(state(&s), empty);
    // The next call, once the bytes are in, switches.
    assert_eq!(files.switch(&set, &mut s, "de"), Ok(true));
    let before = state(&s);

    files.files.remove("fr-CA.mloc");
    assert_eq!(files.switch(&set, &mut s, "fr-CA"), Err(Load::Lost));
    assert_eq!(state(&s), before);

    // A damaged table, and another language's under the name.
    let de = files.files["de.mloc"].clone();
    for bytes in [de[..de.len() - 1].to_vec(), de] {
        files.files.insert("fr.mloc".into(), bytes);
        assert!(matches!(
            files.switch(&set, &mut s, "fr"),
            Err(Load::Ui(UiError::CookedTable(_)))
        ));
        assert_eq!(state(&s), before);
    }
}

#[test]
fn switch_reads_a_parent_locale() {
    let (set, mut files, mut s) = (set(), Files::new(), Strings::new());
    assert_eq!(files.switch(&set, &mut s, "fr_CA"), Ok(true));
    assert_eq!(files.asked, ["en.mloc", "fr-CA.mloc", "fr.mloc"]);
    assert_eq!(text(&s, "t.quit"), "Quitter");
    assert_eq!(text(&s, "t.play"), "Jouer", "from its parent");
    assert!(s.take_missing().is_empty());
    // A region with no table of its own reads the parent's and keeps its tag.
    assert_eq!(files.switch(&set, &mut s, "de-AT"), Ok(true));
    assert_eq!(files.asked, ["de.mloc"]);
    assert_eq!(s.locale(), "de-AT");
    assert_eq!(s.locales().collect::<Vec<_>>(), ["de", "en"]);
}

#[test]
fn an_unknown_locale_is_an_error() {
    let (set, mut files, mut s) = (set(), Files::new(), Strings::new());
    files.switch(&set, &mut s, "fr").unwrap();
    let before = state(&s);
    for wanted in ["ja", "not a tag", "../en"] {
        assert!(matches!(
            files.switch(&set, &mut s, wanted),
            Err(Load::Ui(UiError::UnknownLocale(_)))
        ));
        assert!(files.asked.is_empty());
        assert_eq!(state(&s), before);
    }
}

#[test]
fn the_fallback_cannot_be_removed() {
    let (set, mut files, mut s) = (set(), Files::new(), Strings::new());
    files.switch(&set, &mut s, "fr-CA").unwrap();
    let before = state(&s);
    for tag in ["en", "fr-CA", "fr_ca", "fr", "de", "not a tag"] {
        assert_eq!(s.remove(tag), None, "{tag}");
        assert_eq!(state(&s), before);
    }
    s.set_locale("en").unwrap();
    let revision = s.revision();
    assert_eq!(s.remove("fr_CA").unwrap().locale, "fr-CA");
    assert!(s.revision() > revision);
    assert_eq!(s.remove("en"), None);
}
