//! Messages and locales (UI-11, reviews/ui11-ruling.md point 11): the MessageFormat 2 subset,
//! CLDR plurals and numbers for the ten test locales, locale fallback, the pseudo-locale and
//! the lint. Every string is written here or read from `tests/fixtures/strings/`.

use std::path::Path;

use euc_ui_core::{
    lint_tables, match_locale, normalise_locale, LocArg, LocError, LocIssueKind, LocKey,
    LocSeverity, Message, PluralCategory, PseudoLoc, StringTable, Strings, UiError,
};

fn fixture(locale: &str) -> StringTable {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/strings")
        .join(locale)
        .join("fixture.ron");
    let text = std::fs::read_to_string(&path).expect("fixture table");
    StringTable::from_ron(locale, &text).expect("fixture table parses")
}

/// One table in `locale` holding `lines`, current.
fn strings(locale: &str, lines: &[(&str, &str)]) -> Strings {
    let mut table = StringTable::new(locale);
    for (id, text) in lines {
        table.insert(id, *text).unwrap();
    }
    let mut s = Strings::new();
    s.add(table);
    s
}

fn key(id: &str) -> LocKey {
    LocKey::from_id(id)
}

fn fmt(s: &Strings, id: &str, args: &[(&str, LocArg)]) -> String {
    s.format(key(id), args)
}

#[test]
fn mf2_simple_messages_and_escapes() {
    let s = strings(
        "en",
        &[
            ("plain", "Play"),
            ("args", "{$ammo}/{$reserve}"),
            ("escapes", "\\{braces\\} \\\\ and | bar"),
            ("quoted", "{|{$not} a variable \\| ok|} and {5}"),
            ("spaced", "{ $name } and {$name :string}"),
            ("quoted.pattern", "{{  kept spaces  }}"),
            ("lead", "  lead"),
        ],
    );
    assert_eq!(fmt(&s, "plain", &[]), "Play");
    let ammo = [("ammo", 30u32.into()), ("reserve", 90u32.into())];
    assert_eq!(fmt(&s, "args", &ammo), "30/90");
    assert_eq!(fmt(&s, "escapes", &[]), "{braces} \\ and | bar");
    assert_eq!(fmt(&s, "quoted", &[]), "{$not} a variable | ok and 5");
    assert_eq!(fmt(&s, "spaced", &[("name", "Ana".into())]), "Ana and Ana");
    assert_eq!(fmt(&s, "quoted.pattern", &[]), "  kept spaces  ");
    assert_eq!(fmt(&s, "lead", &[]), "  lead");
    assert!(s.take_missing().is_empty());
    let m =
        Message::parse(".input {$n :number} .match $n one {{{$n} {$unit}}} * {{{$n}}}").unwrap();
    assert_eq!(m.variables(), ["n", "unit"]);
}

#[test]
fn mf2_rejects_bad_syntax_without_panic() {
    let syntax = |m: &str| matches!(Message::parse(m), Err(LocError::Syntax { .. }));
    for bad in [
        "unclosed {$name",
        "stray } brace",
        "bad \\escape",
        "{|unclosed}",
        "{$}",
        "{$n :number",
        "{{never closed",
        ".input {$n} {{no function}}",
        ".input {$n :number} .input {$n :number} {{twice}}",
        ".match $n * {{undeclared selector}}",
        ".input {$n :number} .match * {{no selector}}",
        ".input {$n :number} .match $n one {{a}} * {{b}} trailing",
        ".unknown {$n} {{x}}",
        "{5x}",
        "{$n:number}x{",
        "",
    ]
    .into_iter()
    .filter(|m| !m.is_empty())
    {
        assert!(
            syntax(bad),
            "{bad:?} is a syntax error: {:?}",
            Message::parse(bad)
        );
    }
    assert_eq!(
        Message::parse(".local $x = {1} {{x}}"),
        Err(LocError::Unsupported(".local"))
    );
    assert_eq!(
        Message::parse("{#b}bold{/b}"),
        Err(LocError::Unsupported("markup"))
    );
    assert_eq!(
        Message::parse("{$n @attr}"),
        Err(LocError::Unsupported("attributes"))
    );
    assert_eq!(
        Message::parse("{$d :datetime}"),
        Err(LocError::UnknownFunction("datetime".into()))
    );
    assert_eq!(
        Message::parse("{$n :number style=percent}"),
        Err(LocError::BadOption {
            function: "number".into(),
            option: "style".into()
        })
    );
    assert_eq!(
        Message::parse("{$n :number useGrouping=always}"),
        Err(LocError::BadOption {
            function: "number".into(),
            option: "useGrouping".into()
        })
    );
    assert_eq!(
        Message::parse("{$s :string select=exact}"),
        Err(LocError::BadOption {
            function: "string".into(),
            option: "select".into()
        })
    );
    assert_eq!(
        Message::parse(".input {$n :number} .match $n one {{a}}"),
        Err(LocError::NoCatchAll)
    );
    assert_eq!(
        Message::parse(".input {$n :number} .match $n one {{a}} one {{b}} * {{c}}"),
        Err(LocError::DuplicateVariant)
    );
    // A message as full of variants as a table takes: each one counts, up to the last.
    let mut full = String::from(".input {$n :number} .match $n * {{}}");
    for n in 0.. {
        let variant = format!(" {n} {{{{}}}}");
        if full.len() + variant.len() + 6 > 64 << 10 {
            break;
        }
        full += &variant;
    }
    Message::parse(&full).unwrap();
    assert_eq!(
        Message::parse(&format!("{full} 0 {{{{}}}}")),
        Err(LocError::DuplicateVariant)
    );
    // Every prefix and every byte-flipped copy of a valid message parses or errors; none panics.
    let valid = ".input {$n :integer select=ordinal} .input {$g :string} .match $n $g one female {{{$n}st, {|her|}}} * * {{{$n :number minimumFractionDigits=2}}}";
    for end in 0..=valid.len() {
        if valid.is_char_boundary(end) {
            let _ = Message::parse(&valid[..end]);
        }
    }
    for at in 0..valid.len() {
        for b in *b"{}$|\\. *:=" {
            let mut bytes = valid.as_bytes().to_vec();
            bytes[at] = b;
            let _ = Message::parse(&String::from_utf8_lossy(&bytes));
        }
    }
}

#[test]
fn mf2_legacy_placeholder_is_an_error() {
    assert_eq!(
        Message::parse("Hello {name}"),
        Err(LocError::LegacyPlaceholder("name".into()))
    );
    assert_eq!(
        Message::parse("{ players }/{cap}"),
        Err(LocError::LegacyPlaceholder("players".into()))
    );
    // A table with the old form fails loudly, naming the id.
    let err = StringTable::from_ron("en", r#"{"hud.ammo": "{ammo}/{reserve}"}"#).unwrap_err();
    assert_eq!(
        err,
        UiError::Loc {
            id: "hud.ammo".into(),
            error: LocError::LegacyPlaceholder("ammo".into())
        }
    );
    let mut table = StringTable::new("en");
    assert!(table.insert("x.y", "{name}").is_err());
    assert!(table.is_empty());
}

#[test]
fn plural_categories_for_the_ten_locales() {
    use PluralCategory::*;
    let cases: [(&str, &[(f64, PluralCategory)]); 10] = [
        (
            "en",
            &[(1.0, One), (0.0, Other), (2.0, Other), (21.0, Other)],
        ),
        (
            "fr",
            &[(0.0, One), (1.0, One), (2.0, Other), (1_000_000.0, Many)],
        ),
        ("de", &[(1.0, One), (0.0, Other), (2.0, Other)]),
        ("es", &[(1.0, One), (0.0, Other), (2.0, Other)]),
        ("pt-BR", &[(0.0, One), (1.0, One), (2.0, Other)]),
        (
            "ru",
            &[
                (1.0, One),
                (2.0, Few),
                (5.0, Many),
                (21.0, One),
                (11.0, Many),
            ],
        ),
        ("ja", &[(0.0, Other), (1.0, Other), (2.0, Other)]),
        ("ko", &[(1.0, Other), (2.0, Other)]),
        ("zh-Hans", &[(1.0, Other), (2.0, Other)]),
        (
            "ar",
            &[
                (0.0, Zero),
                (1.0, One),
                (2.0, Two),
                (3.0, Few),
                (11.0, Many),
                (100.0, Other),
            ],
        ),
    ];
    let mut s = Strings::new();
    for (locale, _) in &cases {
        s.add(StringTable::new(*locale));
    }
    for (locale, samples) in cases {
        s.set_locale(locale).unwrap();
        assert_eq!(s.locale(), locale);
        for (n, category) in samples {
            assert_eq!(s.plural_category(*n, false), *category, "{locale} {n}");
        }
    }
    s.set_locale("ar").unwrap();
    assert_eq!(s.plural_categories(false), PluralCategory::ALL);
    s.set_locale("en").unwrap();
    assert_eq!(s.plural_category(2.0, true), Two);
    assert_eq!(s.plural_categories(true), [One, Two, Few, Other]);
}

#[test]
fn plural_select_uses_visible_fraction_digits() {
    let s = strings(
        "en",
        &[
            (
                "plain",
                ".input {$n :number} .match $n one {{one}} * {{other}}",
            ),
            (
                "shown",
                ".input {$n :number minimumFractionDigits=1} .match $n one {{one {$n}}} * {{other {$n}}}",
            ),
        ],
    );
    assert_eq!(fmt(&s, "plain", &[("n", 1.into())]), "one");
    assert_eq!(fmt(&s, "plain", &[("n", 1.0.into())]), "one");
    assert_eq!(fmt(&s, "plain", &[("n", 1.5.into())]), "other");
    // "1.0" has a visible fraction digit, so it is not English "one".
    assert_eq!(fmt(&s, "shown", &[("n", 1.into())]), "other 1.0");
    assert_eq!(fmt(&s, "shown", &[("n", 2.into())]), "other 2.0");
    assert_eq!(s.plural_category(1.0, false), PluralCategory::One);
}

#[test]
fn ordinal_select_in_english() {
    let mut s = Strings::new();
    s.add(fixture("en"));
    let place = |n: i64| fmt(&s, "fixture.place", &[("n", LocArg::Int(n))]);
    let got: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 101, 112]
        .into_iter()
        .map(place)
        .collect();
    assert_eq!(
        got,
        [
            "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd", "101st",
            "112th"
        ]
    );
}

#[test]
fn exact_number_keys_beat_categories() {
    let lines = [(
        "m",
        ".input {$n :integer} .match $n 1 {{exactly one}} one {{category one}} 0 {{none}} * {{other}}",
    )];
    let en = strings("en", &lines);
    assert_eq!(fmt(&en, "m", &[("n", 1.into())]), "exactly one");
    assert_eq!(fmt(&en, "m", &[("n", 0.into())]), "none");
    assert_eq!(fmt(&en, "m", &[("n", 7.into())]), "other");
    // French 0 is "one", but the exact key still wins; 1.0 as an integer is exactly 1.
    let fr = strings("fr", &lines);
    assert_eq!(fmt(&fr, "m", &[("n", 0.into())]), "none");
    assert_eq!(fmt(&fr, "m", &[("n", 1.0.into())]), "exactly one");
    let exact = strings(
        "en",
        &[(
            "m",
            ".input {$n :number select=exact} .match $n 1 {{exactly one}} one {{never}} * {{other}}",
        )],
    );
    assert_eq!(fmt(&exact, "m", &[("n", 1.into())]), "exactly one");
    assert_eq!(fmt(&exact, "m", &[("n", 1.5.into())]), "other");
    let mut s = Strings::new();
    s.add(fixture("en"));
    assert_eq!(fmt(&s, "fixture.items", &[("count", 0.into())]), "No items");
    assert_eq!(fmt(&s, "fixture.items", &[("count", 1.into())]), "1 item");
    assert_eq!(fmt(&s, "fixture.items", &[("count", 3.into())]), "3 items");
}

#[test]
fn string_select_for_gender() {
    let mut s = Strings::new();
    s.add(fixture("en"));
    s.add(fixture("ru"));
    let joined = |s: &Strings, gender: &str| {
        fmt(
            s,
            "fixture.joined",
            &[("gender", gender.into()), ("name", "Sam".into())],
        )
    };
    assert_eq!(joined(&s, "female"), "Sam joined her team");
    assert_eq!(joined(&s, "male"), "Sam joined his team");
    assert_eq!(joined(&s, "other"), "Sam joined their team");
    s.set_locale("ru").unwrap();
    assert_eq!(joined(&s, "female"), "Sam присоединилась к команде");
    assert_eq!(joined(&s, "male"), "Sam присоединился к команде");
    // A missing selector argument takes the catch-all and is reported.
    assert_eq!(
        fmt(&s, "fixture.joined", &[("name", "Sam".into())]),
        "Sam присоединился к команде"
    );
    assert_eq!(s.take_missing(), [key("fixture.joined")]);
}

#[test]
fn number_formatting_follows_the_locale() {
    let lines = [
        ("n", "{$n :number}"),
        ("whole", "{$n :integer}"),
        ("never", "{$n :number useGrouping=never}"),
        (
            "two",
            "{$n :number minimumFractionDigits=2 maximumFractionDigits=2}",
        ),
    ];
    let mut s = Strings::new();
    for locale in ["en", "de", "fr", "ar"] {
        let mut table = StringTable::new(locale);
        for (id, text) in lines {
            table.insert(id, text).unwrap();
        }
        s.add(table);
    }
    let big = [("n", LocArg::Float(1_234_567.891))];
    let mut shown = Vec::new();
    for locale in [
        "en",
        "de",
        "fr",
        "ar",
        "ar-EG",
        "ar-u-nu-arab",
        "ar-u-nu-latn",
    ] {
        s.set_locale(locale).unwrap();
        shown.push((
            fmt(&s, "n", &big),
            fmt(&s, "whole", &big),
            fmt(&s, "never", &big),
            fmt(&s, "two", &[("n", LocArg::Int(5))]),
        ));
    }
    let row = |a: &str, b: &str, c: &str, d: &str| {
        (a.to_string(), b.to_string(), c.to_string(), d.to_string())
    };
    let arab = row(
        "\u{661}\u{66c}\u{662}\u{663}\u{664}\u{66c}\u{665}\u{666}\u{667}\u{66b}\u{668}\u{669}\u{661}",
                "\u{661}\u{66c}\u{662}\u{663}\u{664}\u{66c}\u{665}\u{666}\u{668}",
                "\u{661}\u{662}\u{663}\u{664}\u{665}\u{666}\u{667}\u{66b}\u{668}\u{669}\u{661}",
                "\u{665}\u{66b}\u{660}\u{660}"
            );
    assert_eq!(
        shown,
        [
            row("1,234,567.891", "1,234,568", "1234567.891", "5.00"),
            row("1.234.567,891", "1.234.568", "1234567,891", "5,00"),
            // French groups with a narrow no-break space (U+202F).
            row(
                "1\u{202f}234\u{202f}567,891",
                "1\u{202f}234\u{202f}568",
                "1234567,891",
                "5,00"
            ),
            // Plain `ar` has used Latin digits by default since CLDR 46; Egypt keeps
            // Arabic-Indic digits and Arabic separators, as `-u-nu-arab` asks for anywhere.
            row("1,234,567.891", "1,234,568", "1234567.891", "5.00"),
            arab.clone(),
            arab,
            // `-u-nu-latn` asks for Latin digits.
            row("1,234,567.891", "1,234,568", "1234567.891", "5.00"),
        ]
    );
    assert!(s.take_missing().is_empty());
}

#[test]
fn unannotated_placeholders_format_as_before() {
    let lines = [("m", "{$i} {$f} {$w} {$s}")];
    let args = [
        ("i", LocArg::Int(1_234_567)),
        ("f", LocArg::Float(2.5)),
        ("w", LocArg::Float(3.0)),
        ("s", LocArg::Str("Ana".into())),
    ];
    for locale in ["en", "de", "ar"] {
        let s = strings(locale, &lines);
        // `LocArg`'s own `Display`: no grouping, no locale digits.
        assert_eq!(fmt(&s, "m", &args), "1234567 2.50 3 Ana");
    }
}

#[test]
fn missing_argument_draws_fallback_and_is_reported() {
    let s = strings(
        "en",
        &[("greet", "Hello {$name}, {$n :number}"), ("ok", "Fine")],
    );
    assert_eq!(fmt(&s, "greet", &[]), "Hello {$name}, {$n}");
    assert_eq!(s.take_missing(), [key("greet")]);
    // A number function given text it cannot read draws the fallback as well.
    assert_eq!(
        fmt(&s, "greet", &[("name", "Ana".into()), ("n", "many".into())]),
        "Hello Ana, {$n}"
    );
    assert_eq!(s.take_missing(), [key("greet")]);
    assert_eq!(
        fmt(&s, "greet", &[("name", "Ana".into()), ("n", "12".into())]),
        "Hello Ana, 12"
    );
    assert_eq!(fmt(&s, "ok", &[]), "Fine");
    assert!(s.take_missing().is_empty());
}

#[test]
fn locale_tags_normalise_and_fall_back_through_cldr_parents() {
    assert_eq!(normalise_locale("pt_br").as_deref(), Some("pt-BR"));
    assert_eq!(normalise_locale("PT-br").as_deref(), Some("pt-BR"));
    assert_eq!(normalise_locale("zh-hans").as_deref(), Some("zh-Hans"));
    assert_eq!(normalise_locale("not a tag"), None);
    let mut s = Strings::new();
    s.add(StringTable::from_ron("en", r#"{"t": "Title", "only.en": "English"}"#).unwrap());
    s.add(StringTable::from_ron("fr", r#"{"t": "Titre", "only.en": "Anglais"}"#).unwrap());
    s.add(StringTable::from_ron("pt", r#"{"t": "Título", "only.en": "Inglês"}"#).unwrap());
    s.add(StringTable::from_ron("zh_hans", r#"{"t": "标题", "only.en": "英语"}"#).unwrap());
    assert_eq!(
        s.locales().collect::<Vec<_>>(),
        ["en", "fr", "pt", "zh-Hans"]
    );
    let before = s.revision();
    s.set_locale("fr-CA").unwrap();
    assert!(s.revision() > before);
    assert_eq!(s.locale(), "fr-CA");
    assert_eq!(s.get(key("t")), "Titre");
    s.set_locale("pt_br").unwrap();
    assert_eq!(s.locale(), "pt-BR");
    assert_eq!(s.get(key("t")), "Título");
    s.set_locale("zh-Hans-CN").unwrap();
    assert_eq!(s.get(key("t")), "标题");
    s.set_locale("en-GB").unwrap();
    assert_eq!(s.get(key("only.en")), "English");
    // Keys found through a CLDR parent are not missing.
    assert!(s.take_missing().is_empty());
    // Nothing in the chain is loaded: an error, and nothing changes.
    let at = s.revision();
    assert_eq!(
        s.set_locale("de-AT"),
        Err(UiError::UnknownLocale("de-AT".into()))
    );
    assert!(s.set_locale("not a tag").is_err());
    assert_eq!((s.locale(), s.revision()), ("en-GB", at));
    s.set_locale("").unwrap();
    assert_eq!(s.locale(), "en");
}

#[test]
fn keys_served_from_the_fallback_table_are_reported_missing() {
    let mut s = Strings::new();
    s.add(StringTable::from_ron("en", r#"{"a": "A", "b": "B {$n :number}"}"#).unwrap());
    s.add(StringTable::from_ron("de", r#"{"a": "Ä"}"#).unwrap());
    s.set_locale("de").unwrap();
    assert_eq!(s.get(key("a")), "Ä");
    // Drawn from English, with English number formatting, and reported.
    assert_eq!(fmt(&s, "b", &[("n", 1234.into())]), "B 1,234");
    assert_eq!(s.take_missing(), [key("b")]);
    assert_eq!(s.audit("de"), ["b"]);
    s.set_locale("en").unwrap();
    assert_eq!(s.get(key("b")), "B {$n}");
    assert_eq!(s.take_missing(), [key("b")]);
    assert_eq!(fmt(&s, "b", &[("n", 1.into())]), "B 1");
    assert!(s.take_missing().is_empty());
}

#[test]
fn pseudo_expanded_leaves_arguments_alone() {
    let mut s = strings("en", &[("greet", "Hello {$name}, {|again|}")]);
    let before = s.revision();
    s.set_pseudo(PseudoLoc::Expanded);
    assert!(s.revision() > before);
    let text = fmt(&s, "greet", &[("name", "Ana Conner".into())]);
    // Literal text accented, the player's name as given, then padded by 40%.
    let body = "Héllö Ana Conner, ágáíñ";
    let pad = (body.chars().count() * 2).div_ceil(5);
    assert_eq!(text, format!("[{body}{}]", "~".repeat(pad)));
}

#[test]
fn rich_entries_read_with_comment_and_max_chars() {
    let en = fixture("en");
    let title = en.entry(key("fixture.title")).unwrap();
    assert_eq!(title.text, "Fixture");
    assert_eq!(title.comment, "The heading of the test screen.");
    assert_eq!(title.max_chars, Some(24));
    assert_eq!(title.context, "test");
    let plain = en.entry(key("fixture.distance")).unwrap();
    assert_eq!((plain.comment.as_str(), plain.max_chars), ("", None));
    assert!(en.message(key("fixture.items")).is_some());
    let mut ids: Vec<&str> = en.ids().collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "fixture.distance",
            "fixture.items",
            "fixture.joined",
            "fixture.place",
            "fixture.title"
        ]
    );
    assert!(StringTable::from_ron("en", r#"{"a": (text: "x", colour: "red")}"#).is_err());
    // Every fixture locale reads.
    for locale in ["fr", "ru", "ar", "ja"] {
        assert_eq!(fixture(locale).len(), 5, "{locale}");
    }
}

#[test]
fn lint_finds_each_issue_kind() {
    let source = StringTable::from_ron(
        "en",
        r#"{
            "a": "A {$x}",
            "p": ".input {$n :integer} .match $n one {{one}} * {{other}}",
            "long": (text: "Long text", max_chars: Some(4)),
        }"#,
    )
    .unwrap();
    let mut ru = StringTable::new("ru");
    ru.read_ron_lenient(
        r#"{
            "a": "A {$y}",
            "p": ".input {$n :integer} .match $n one {{один}} * {{много}}",
            "stale": "Old",
            "bad": "{name}",
        }"#,
    )
    .unwrap();
    let bad_tag =
        StringTable::from_ron("not a tag!", r#"{"a": "A {$x}", "p": "P", "long": "L"}"#).unwrap();
    let issues = lint_tables(&source, &[&ru, &bad_tag], &["code.only"]);
    let found: Vec<(&str, &str, &LocIssueKind)> = issues
        .iter()
        .map(|i| (i.locale.as_str(), i.id.as_str(), &i.kind))
        .collect();
    let expect = [
        ("en", "code.only", LocIssueKind::MissingKey),
        ("en", "long", LocIssueKind::TooLong { max: 4, len: 9 }),
        (
            "ru",
            "bad",
            LocIssueKind::Syntax(LocError::LegacyPlaceholder("name".into()).to_string()),
        ),
        ("ru", "code.only", LocIssueKind::MissingKey),
        ("ru", "long", LocIssueKind::MissingKey),
        ("ru", "a", LocIssueKind::UnknownVariable("y".into())),
        (
            "ru",
            "p",
            LocIssueKind::PluralCategoryNotCovered(PluralCategory::Few),
        ),
        (
            "ru",
            "p",
            LocIssueKind::PluralCategoryNotCovered(PluralCategory::Many),
        ),
        ("ru", "stale", LocIssueKind::StaleKey),
        ("not a tag!", "", LocIssueKind::BadLocale),
        ("not a tag!", "code.only", LocIssueKind::MissingKey),
    ];
    for (locale, id, kind) in &expect {
        assert!(
            found.contains(&(*locale, *id, kind)),
            "{locale} {id} {kind:?} in {issues:#?}"
        );
    }
    assert_eq!(issues.len(), expect.len(), "{issues:#?}");
    for issue in &issues {
        assert_eq!(issue.severity, issue.kind.severity());
    }
    assert_eq!(
        issues
            .iter()
            .filter(|i| i.severity == LocSeverity::Error)
            .count(),
        7
    );
    // The fixtures are clean: no error and no warning.
    let fixtures: Vec<StringTable> = ["fr", "ru", "ar", "ja"].map(fixture).into();
    let others: Vec<&StringTable> = fixtures.iter().collect();
    assert_eq!(lint_tables(&fixture("en"), &others, &[]), []);
}

#[test]
fn the_first_preferred_locale_with_a_table_is_matched() {
    let tables = ["en", "fr", "pt-BR", "zh-Hans"];
    let pick = |preferred: &[&str]| match_locale(preferred, &tables);
    let some = |tag: &str| Some(tag.to_string());
    // The player's order decides, not the tables'.
    assert_eq!(pick(&["de-DE", "fr-FR", "en-US"]), some("fr-FR"));
    assert_eq!(pick(&["en-US", "fr-FR"]), some("en-US"));
    // The region stays, for its number format, though the text is the parent's.
    assert_eq!(pick(&["fr-CA"]), some("fr-CA"));
    // POSIX and lower-case spellings are normalised; what is not a tag is passed over.
    assert_eq!(pick(&["not a tag", "", "pt_br"]), some("pt-BR"));
    // What each system says for Chinese. Traditional does not read Simplified.
    assert_eq!(pick(&["zh-Hans-CN"]), some("zh-Hans-CN"));
    assert_eq!(pick(&["zh-CN"]), some("zh-CN"));
    assert_eq!(pick(&["zh-Hant-TW", "zh-TW"]), None);
    // A region with no table reads another region's, under that table's tag, before the next
    // language in the player's list.
    assert_eq!(pick(&["pt-PT"]), some("pt-BR"));
    assert_eq!(pick(&["pt-PT", "fr"]), some("pt-BR"));
    assert_eq!(
        match_locale(&["en-GB", "fr"], &["fr", "en-US"]),
        some("en-US")
    );
    assert_eq!(match_locale(&["es-CL"], &["es-MX", "es-AR"]), some("es-AR"));
    // A parent comes before another region.
    assert_eq!(match_locale(&["pt-PT"], &["pt-BR", "pt"]), some("pt-PT"));
    assert_eq!(pick(&["ja-JP", "ko"]), None);
    assert_eq!(pick(&[]), None);
    assert_eq!(match_locale(&["en"], &[]), None);

    // Whatever it picks, `set_locale` takes.
    let mut s = Strings::new();
    for tag in tables {
        s.add(StringTable::new(tag));
    }
    let loaded: Vec<String> = s.locales().map(String::from).collect();
    let loaded: Vec<&str> = loaded.iter().map(String::as_str).collect();
    for (tag, shown) in [
        ("fr-CA", "fr-CA"),
        ("zh-CN", "zh-CN"),
        ("zh-Hans-CN", "zh-Hans-CN"),
        ("pt-BR", "pt-BR"),
        ("pt-PT", "pt-BR"),
        ("en-GB", "en-GB"),
    ] {
        let picked = match_locale(&[tag], &loaded).unwrap();
        s.set_locale(&picked).unwrap();
        assert_eq!(s.locale(), shown);
    }
}
