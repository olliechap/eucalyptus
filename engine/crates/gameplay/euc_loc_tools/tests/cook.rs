//! The string cook (UI-34, reviews/ui34-ruling.md), over tables generated here.

use std::path::Path;

use euc_asset_db::{AssetDb, DbSettings};
use euc_asset_pipeline::{Content, ContentSource, CookMode, CookTarget, Cooker, PipelineSettings};
use euc_loc_tools::{
    cook, read_strings, write, CookError, CookInput, CookOutput, LocaleFiles, SourceFile,
    LOCALES_FILE,
};
use euc_ui_core::{LocIssue, LocIssueKind, LocKey, LocSeverity, LocaleSet, StringTable, Strings};
use euc_verify_harness::scratch_dir;

const MENU_EN: &str = r#"{"menu.play": "Play", "locale.name": "English"}"#;
const MENU_FR: &str = r#"{"menu.play": "Jouer", "locale.name": "{|Français|}"}"#;

fn locale(name: &str, tables: &[&str]) -> LocaleFiles {
    LocaleFiles {
        locale: name.into(),
        files: tables
            .iter()
            .enumerate()
            .map(|(at, text)| SourceFile {
                name: format!("strings/{name}/{at}.ron"),
                text: (*text).into(),
            })
            .collect(),
    }
}

fn input(locales: Vec<LocaleFiles>) -> CookInput {
    CookInput {
        locales,
        source: "en".into(),
        ..CookInput::default()
    }
}

fn file<'a>(output: &'a CookOutput, name: &str) -> &'a [u8] {
    &output
        .files
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .bytes
}

fn lint(result: Result<CookOutput, CookError>) -> Vec<LocIssue> {
    match result {
        Err(CookError::Lint(issues)) => issues,
        other => panic!("expected a lint error, got {other:?}"),
    }
}

#[test]
fn cook_writes_a_table_per_locale_and_the_index() {
    let shop = r#"{"shop.title": (text: "Shop", comment: "a heading")}"#;
    let mut given = input(vec![
        locale("fr", &[MENU_FR, r#"{"shop.title": "Boutique"}"#]),
        locale("en", &[MENU_EN, shop]),
        locale(
            "pt_br",
            &[r#"{"menu.play": "Jogar", "shop.title": "Loja", "locale.name": "x"}"#],
        ),
        locale(
            "de",
            &[r#"{"menu.play": "Los", "shop.title": "Laden", "locale.name": ""}"#],
        ),
    ]);
    given.names.insert("pt-BR".into(), "Português".into());
    let output = cook(&given).unwrap();
    assert_eq!(output.warnings, []);
    assert_eq!(output.strings, 3);
    let names: Vec<&str> = output.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["de.mloc", "en.mloc", "fr.mloc", "pt-BR.mloc", LOCALES_FILE]
    );
    let en = StringTable::from_mloc(file(&output, "en.mloc")).unwrap();
    assert_eq!(en.len(), 3);
    assert_eq!(en.get(LocKey::from_id("shop.title")), Some("Shop"));
    assert_eq!(en.ids().count(), 0);

    let index = std::str::from_utf8(file(&output, LOCALES_FILE)).unwrap();
    let set = LocaleSet::from_ron(index).unwrap();
    assert_eq!(set.source(), "en");
    // From the string, `--name` over the string, and the tag when the string is empty.
    let listed: Vec<(&str, &str)> = set
        .locales()
        .iter()
        .map(|l| (l.tag.as_str(), l.name.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("de", "de"),
            ("en", "English"),
            ("fr", "Français"),
            ("pt-BR", "Português")
        ]
    );
    for l in set.locales() {
        assert_eq!(l.strings, 3);
        let bytes = file(&output, &format!("{}.mloc", l.tag));
        assert_eq!(l.bytes as usize, bytes.len());
    }

    // Folder order does not matter, and `ids` puts the ids in.
    given.locales.reverse();
    assert_eq!(cook(&given).unwrap(), output);
    given.ids = true;
    let with_ids = cook(&given).unwrap();
    let en = StringTable::from_mloc(file(&with_ids, "en.mloc")).unwrap();
    assert!(en.ids().any(|id| id == "shop.title"));
}

#[test]
fn cook_stops_on_a_lint_error_and_writes_nothing() {
    let missing = input(vec![locale("en", &[MENU_EN]), locale("fr", &["{}"])]);
    let issues = lint(cook(&missing));
    assert!(issues.iter().all(|i| i.kind == LocIssueKind::MissingKey));
    assert_eq!(issues.len(), 2);
    let broken = input(vec![locale("en", &[MENU_EN, r#"{"menu.bad": "{"}"#])]);
    let text = cook(&broken).unwrap_err().to_string();
    assert!(text.starts_with("1 errors"), "{text}");
    let not_ron = input(vec![locale("en", &[MENU_EN, "nonsense"])]);
    assert_eq!(lint(cook(&not_ron))[0].id, "strings/en/1.ron");
    let bad_tag = input(vec![
        locale("en", &[MENU_EN]),
        locale("not a tag", &[MENU_EN]),
    ]);
    assert_eq!(lint(cook(&bad_tag))[0].kind, LocIssueKind::BadLocale);

    let twice = input(vec![
        locale("en", &[MENU_EN]),
        locale("pt-BR", &[MENU_EN]),
        locale("pt_br", &[MENU_EN]),
    ]);
    assert!(matches!(cook(&twice), Err(CookError::SameLocale { .. })));
    let mut elsewhere = input(vec![locale("en", &[MENU_EN])]);
    elsewhere.source = "de".into();
    assert!(matches!(cook(&elsewhere), Err(CookError::NoSource(_))));
    // `cook` touches no file and `write` takes only what it returns, so an error writes nothing.
}

#[test]
fn allow_missing_excuses_one_locale_but_not_the_source() {
    let mut given = input(vec![
        locale("en", &[MENU_EN]),
        locale("fr", &[r#"{"menu.play": "Jouer"}"#]),
        locale("pt-BR", &[r#"{"locale.name": "Português"}"#]),
    ]);
    given.allow_missing = vec!["pt_br".into()];
    let issues = lint(cook(&given));
    let of = |severity| {
        let mut found: Vec<&str> = issues
            .iter()
            .filter(|i| i.severity == severity)
            .map(|i| i.locale.as_str())
            .collect();
        found.sort_unstable();
        found
    };
    assert_eq!(of(LocSeverity::Error), ["fr"]);
    assert_eq!(of(LocSeverity::Warning), ["pt-BR"]);
    given.allow_missing.push("fr".into());
    assert_eq!(cook(&given).unwrap().warnings.len(), 2);

    // An id only the code names: no locale is excused for the source.
    given.allow_missing.push("en".into());
    given.code_ids = vec!["menu.code".into()];
    let issues = lint(cook(&given));
    let errors: Vec<&LocIssue> = issues
        .iter()
        .filter(|i| i.severity == LocSeverity::Error)
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        (errors[0].locale.as_str(), errors[0].id.as_str()),
        ("en", "menu.code")
    );
    // A locale that is not there is a typing mistake.
    given.allow_missing = vec!["es".into()];
    assert!(matches!(cook(&given), Err(CookError::NoLocale(tag)) if tag == "es"));
}

fn listing(dir: &Path) -> Vec<(String, std::time::SystemTime)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                e.metadata().unwrap().modified().unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn an_unchanged_cook_writes_nothing() {
    let scratch = scratch_dir("an_unchanged_cook_writes_nothing");
    let strings = scratch.path().join("strings");
    for (locale, text) in [("en", MENU_EN), ("fr", MENU_FR)] {
        std::fs::create_dir_all(strings.join(locale).join("menus")).unwrap();
        std::fs::write(strings.join(locale).join("menus/menu.ron"), text).unwrap();
    }
    let out = scratch.path().join("content/loc");
    let run = || {
        let output = cook(&input(read_strings(&strings).unwrap())).unwrap();
        write(&output, &out).unwrap()
    };
    let first = run();
    assert_eq!((first.written.len(), first.unchanged), (3, 0));
    let before = listing(&out);
    assert_eq!(before.len(), 3, "no temporary file is left: {before:?}");
    let second = run();
    assert_eq!((second.written.len(), second.unchanged), (0, 3));
    assert_eq!(listing(&out), before);

    // One language changed: its table, and the list when the size moved.
    std::fs::write(
        strings.join("fr/menus/menu.ron"),
        MENU_FR.replace("Jouer", "Jouez"),
    )
    .unwrap();
    assert_eq!(run().written, [out.join("fr.mloc")]);
    // One language gone: its table is reported and stays.
    std::fs::remove_dir_all(strings.join("fr")).unwrap();
    let gone = run();
    assert_eq!(gone.stale, [out.join("fr.mloc")]);
    assert!(out.join("fr.mloc").exists());
    assert_eq!(gone.written, [out.join(LOCALES_FILE)]);
}

/// The other half of `euc_asset_pipeline`'s `a_string_table_is_packed_as_it_is`, which cannot
/// see the string tables: a cook's files through a package and into `Strings`.
#[test]
fn a_cooked_table_loads_from_a_package() {
    let scratch = scratch_dir("a_cooked_table_loads_from_a_package");
    let content = scratch.path().join("content");
    let output = cook(&input(vec![
        locale("en", &[MENU_EN]),
        locale("fr", &[MENU_FR]),
    ]))
    .unwrap();
    write(&output, &content.join("loc")).unwrap();
    let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
    let packed = scratch.path().join("out");
    let report = Cooker::with_settings(scratch.path(), &content, PipelineSettings::default())
        .unwrap()
        .cook(
            &mut db,
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&packed),
        )
        .unwrap();
    assert!(report.errors().is_empty(), "{:?}", report.errors());

    let package = Content::open(ContentSource::at(packed.join("editor"))).unwrap();
    assert!(package.is_cooked());
    let set = LocaleSet::from_ron(&package.text("loc/locales.ron").unwrap()).unwrap();
    let mut strings = Strings::new();
    let switched = set.switch::<Box<dyn std::error::Error>>(&mut strings, "fr", &mut |name| {
        Ok(package.read(&format!("loc/{name}"))?)
    });
    assert!(switched.unwrap());
    assert_eq!(strings.get(LocKey::from_id("menu.play")), "Jouer");
    assert_eq!(strings.locales().collect::<Vec<_>>(), ["en", "fr"]);
}
