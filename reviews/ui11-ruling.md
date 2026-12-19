# UI-11 ruling: localisation for 10 languages

Decision Maker for Ollie (delegated while he is away), 2026-12-19.

Read at origin/main `40dede62e`: AGENTS.md; build README "Rules for every work package" and §7.2; UI-11, UI-13, UI-22 and UI-27; the ui-runtime spec (Implementation status, Purpose, What to build 8 and 17, Text, Localisation pipeline, Data formats, Performance budgets, Open-source starting points and its licence flags, Definition of done, Task slicing 8, Invariants, Evolution path v2, Design decisions UI-D6 and UI-D7) and its settings file; `euc_ui_core` (`loc.rs`, `text.rs`, `widget.rs` `TextSource`, `tree.rs`), `euc_ui` (`UiSettings`, `BROWSER_STRINGS`, `TOUCH_STRINGS`, samples); `euc_reflect::loc` and REFL-06 (`euc_knowledge::loc_ids`, `xtask loc-keys`); `euc_package` notices; `deny.toml`; `verify/baselines/reference/euc_ui_core.json` and `euc_verify::budgets`; swash 0.2.10's source; open PR #1110 (UI-12, `origin/claude/ui-12`) and its ruling. Fetched all branches: the highest UI number anywhere is UI-31 (#1110 files UI-28 to UI-31).

**What exists.** `StringTable` (RON map id to text), `Strings` (tables, current locale, one fallback table, `{name}` substitution, `PseudoLoc::Expanded`, missing keys drawn as `⟦id⟧` and reported, `audit`); `ui.locale` is live, `ui.pseudo_loc` is not read. No plural, number or select formatting. Text is shaped by swash, but runs are split by font only and every run is shaped as Latin, left to right (swash's builder defaults), so Arabic would not join; there is no BiDi; wrapping is greedy at spaces. No separate localisation module or crate is planned anywhere: localisation is ui-runtime's (What to build 17; reflection owns only `LocKey`). No `bench_shape`, `bench_open_menu` or locale-switch bench exists.

**Licences found.** `deny.toml` has allowed Unicode-3.0 and Unicode-DFS-2016 since its first version (2026-10-15, co-authored by Ollie), and ICU4X 2.4.0 (`icu_locale_core`, `icu_properties`, `icu_provider`, `zerovec` and the rest) is already in `Cargo.lock` under `url`/`idna`. crates.io today: ICU4X 2.4.0 (Unicode-3.0, MSRV 1.88), `unicode-bidi` 0.3.18 (MIT OR Apache-2.0), `unicode-linebreak` 0.1.5 (Apache-2.0, 2023), `harfrust` 0.16.2 (MIT), `rustybuzz` 0.20.1 (MIT), `fluent-bundle` 0.16 (Apache-2.0 OR MIT), `sys-locale` 0.3.2 (MIT OR Apache-2.0). `euc_package` copies each linked crate's licence text into NOTICES.txt from `cargo metadata`, so the Unicode notice ships without a manual entry.

## Rulings

1. **Split.** UI-11 is XL and becomes seven packages. UI-11 itself, now size L, is the first slice: **messages and locales**. It carries both of the outline's gates, the missing-key lint and the locale-switch budget. BiDi, shaping and line breaking come next as UI-32 (point 12). Messages go first because every one of the ten languages needs plurals and numbers, while BiDi is needed only for Arabic. The two touch different files (`loc` against `text.rs`).

2. **Messages are MessageFormat 2, not Fluent.** The spec names MF2 (What to build 17, Data formats), and UI-D6 rules out hand-rolled plurals. Fluent would bring a second plural data set (`intl_pluralrules`, CLDR from 2022) and a second syntax. The parser and evaluator are in-house, in `euc_ui_core/src/loc/mf2.rs`, as the open-source table says ("in-house MessageFormat 2 parser/evaluator over icu4x primitives"). The subset:
   - Simple messages: text with `{$var}`, `{$var :number opts}`, `{$var :integer opts}`, `{$var :string}`, quoted literals `{|text|}`, and the escapes `\{ \} \| \\`.
   - Complex messages: `.input {$var :fn opts}` declarations, then `.match $a $b` with variants. A key is a literal, a number (exact match, which wins over a category) or `*`. Exactly one all-`*` variant is required.
   - `:number` and `:integer` options: `select` (`plural` by default, `ordinal`, `exact`), `minimumFractionDigits`, `maximumFractionDigits` and `useGrouping` (`auto`, `never`).
   - Not supported in this slice: `.local`, markup (`{#b}`), and every other function (`:datetime` waits for UI-37). These are parse errors, never silent text.
   - `{name}` without `$` is legal MF2 (a literal), but here it is the error `LegacyPlaceholder`. That way an old table fails loudly instead of printing "name".
   - A placeholder with no annotation formats exactly as today (`LocArg`'s `Display`, no grouping). Locale digits and grouping come only from `:number` and `:integer`.
   - Gender, and any other choice, is a `:string` select on an argument the game passes (`.input {$g :string} .match $g female {{…}} male {{…}} * {{…}}`).
   - Messages are parsed when a table is inserted, so `format` never parses.
   - At run time a missing argument draws `{$name}`, as MF2's fallback does, and is reported. Nothing panics.

3. **Crates (decided; the delegated licence approval the spec's licence flag asks for).**
   - ICU4X on the 2.4 line, `default-features = false, features = ["compiled_data"]`, in `[workspace.dependencies]`:
     - `icu_plurals`: cardinal and ordinal categories;
     - `icu_decimal`: locale digits, separators and grouping (with `fixed_decimal`, which it brings);
     - `icu_locale`: `LocaleFallbacker` for CLDR parents (pt-BR to pt to the source table), and BCP-47 parsing through its `icu_locale_core`.
   - The licence is Unicode-3.0, which `deny.toml` already allows. No `[[licenses.exceptions]]` entry and no change to the allow list are needed, so this is covered by the existing policy.
   - Only `euc_ui_core` depends on these crates (README §7.2 one wrapper). No `icu_*` type appears in a public signature. The engine's own `PluralCategory { Zero, One, Two, Few, Many, Other }` crosses the API instead.
   - `deny.toml` bans `icu_plurals`, `icu_decimal` and `icu_locale`, with wrappers `["euc_ui_core"]` plus whatever ICU crates `cargo tree -i` shows pulling them, and the reason "UI-11: CLDR data only through euc_ui_core (reviews/ui11-ruling.md)". `icu_locale_core` and `icu_properties` are not banned, because `idna` already reaches them.
   - No shaping crate (point 12), no `fluent*`, no `sys-locale` (UI-36), no `icu_datetime` (UI-37).
   - AGENTS.md "Licences" gains: "Localisation is decided: ICU4X (`icu_plurals`, `icu_decimal`, `icu_locale`, 2.4 line, Unicode-3.0, already allowed) with compiled CLDR data, only through `euc_ui_core`; messages are MessageFormat 2 with an in-house parser; Fluent is not used. Ruling: reviews/ui11-ruling.md." Copy this ruling to `reviews/ui11-ruling.md` in the PR.
   - The PR records the wasm32 size change of `xtask web`'s 2D fixture. Nothing gates on it. Above 1 MB, the follow-up is per-locale blob data in UI-34.

4. **Data.**
   - Source tables stay RON maps keyed by id. A value is either a plain string or `(text: "…", comment: "…", max_chars: Some(24), context: "…")`, with every field but `text` optional; `StringTable::from_ron` reads both forms. Ids keep REFL-06's grammar and `LocKey` hash.
   - Layout: `strings/<locale>/<feature>.ron`, one folder per BCP-47 tag. REFL-06's scan already reads every `*.ron` under a `strings` folder.
   - Locale tags are normalised (`pt-br` and `pt_BR` become `pt-BR`). `Strings::set_locale("fr-CA")` with only `fr` loaded selects `fr` through CLDR parents; it errors only when nothing in the chain is loaded. A key found in a CLDR parent is not missing. A key served from the game's fallback (source) table while another locale is current is drawn, and is reported by `take_missing` (UI-D7: missing keys are errors).
   - A game ships its tables in its own repository and loads them with `StringTable::from_ron`. The cooked `.mloc` and the XLIFF and PO round trip are UI-34.
   - The engine keeps only its own English UI strings. It migrates `BROWSER_STRINGS`' `{name}` placeholders to `{$name}` and fixes their doc comments.
   - Tests use strings written in the test or under `euc_ui_core/tests/fixtures/strings/{en,fr,ru,ar,ja}/fixture.ron`: a few generic lines (counts, a gender select, a number) that no game uses. Ids are `fixture.*`. They must pass BUILD-26's content check.

5. **The ten languages** the engine targets and tests are en, fr, de, es, pt-BR, ru, ja, ko, zh-Hans and ar. Together they cover Latin, Cyrillic, Han, kana, Hangul and right-to-left Arabic, and the plural shapes one/other, one/few/many and Arabic's six categories. This is a test matrix, not content: a game picks its own languages.

6. **Pseudo-locale.** `PseudoLoc::Expanded` now accents only a message's literal text, never argument values (a player's name stays readable), then pads the result by 40% as today. `ui.pseudo_loc` becomes live: `UiSettings` reads `off` and `expanded` and `apply` calls `set_pseudo`. `rtl` keeps its `phase: 5` option and reads as `Off` until UI-32 adds `PseudoLoc::Rtl`; the settings file says so in a comment.

7. **Missing-key lint: an xtask check backed by a library function.** The agent tool is UI-35.
   - `euc_ui_core::loc::lint_tables(source: &StringTable, others: &[&StringTable], code_ids: &[&str]) -> Vec<LocIssue>`, with `LocIssue { locale, id, kind: LocIssueKind, severity: LocSeverity }`.
   - Errors: `MissingKey` (an id in source or code that a locale lacks), `Syntax(String)`, `UnknownVariable(String)` (a translation uses a variable the source message does not), `BadLocale`.
   - Warnings: `StaleKey` (an id the source lacks), `PluralCategoryNotCovered(PluralCategory)` (an explicit plural `.match` that leaves one of the locale's categories to `*`), `TooLong { max, len }` (literal text over `max_chars`).
   - `cargo run -p xtask -- loc-check --strings <dir> [--rust <dir>]… [--source en]` reads every locale folder, takes code ids from REFL-06's scan of `--rust` folders, prints every issue, and exits 1 on any error. It is the tool a game's build runs.
   - `xtask ci` gains a "loc check" step beside "loc key check", over the fixture folder. `xtask` gains a dependency on `euc_ui_core`.

8. **Locale-switch budget (the qa-lead sign-off, delegated).**
   - The spec's row becomes "Locale switch at runtime (500-widget menu, table parse included)": target ≤ 100 ms, hard limit 300 ms (unchanged), measured by `` `bench_locale_switch` ``.
   - The bench is `euc_ui_core/tests/bench_locale_switch.rs`, `#[ignore]`, on `euc_verify_harness::bench` like `bench_msdf`. Setup builds a 500-widget menu (Text and Button labels under Panels, 16 px, so bitmaps) from generated `en` and `fr` tables of 500 ids: `fr` text is 1.4 times longer, 50 messages are plural matches and 50 use `:number`.
   - One measured sample is a cold switch: `StringTable::from_ron` on the fr RON text, `Strings::add`, `set_locale("fr")` and `UiTree::update` to the first painted frame. Fonts are loaded before the clock starts.
   - `cargo run -p xtask -- budgets-sync --write` adds the row to `verify/baselines/reference/euc_ui_core.json` with `samples: []`, as for the other rows. I approve that protected-path change.
   - The PR states the release-mode cold and warm switch times measured in its container. UI-32 reruns the bench with ar and ja.

9. **Fonts for this slice: none added.** The font plan is fixed now, for UI-32:
   - Bundled for shipping: Ubuntu Light (Latin, Greek and Cyrillic, which is seven of the ten languages) and JetBrains Mono (opt-in). Nothing new.
   - Game-provided: CJK and Arabic fonts, loaded with `TextSystem::load_font` and chained per locale (UI-32). Noto, OFL-1.1, is the recommendation. Noto CJK is roughly 5 to 10 MB per weight per region and about 19 MB as the pan-CJK collection, so it never goes in the engine repository or in every game. The guide says so.
   - Test-only fonts (UI-32): Noto Sans Arabic Regular, and a subset of Noto Sans JP and SC holding only the fixture characters, both OFL-1.1 with `OFL.txt` and their copyright lines, under `euc_ui_core/tests/fonts/`. They are dev-only, so no PKG-25 notice. I approve OFL-1.1 for them, as UI-22's font was approved.

10. **API (binding), `euc_ui_core::loc` (folder `loc/`: `mod.rs`, `mf2.rs`, `lint.rs`), re-exported by `euc_ui`.**
    - New: `Message::parse(&str) -> Result<Message, LocError>` and `Message::variables()`; `LocError`, a `thiserror` enum with `Syntax { offset, what }`, `Unsupported(&'static str)`, `UnknownFunction(String)`, `BadOption { function, option }`, `NoCatchAll`, `DuplicateVariant`, `LegacyPlaceholder(String)`; `StringEntry { text, comment, max_chars, context }`; `StringTable::message(key) -> Option<&Message>`, `entry(key) -> Option<&StringEntry>` and `ids()`; `Strings::plural_category(n: f64, ordinal: bool) -> PluralCategory`; `UiError::Loc { id: String, error: LocError }`, which `insert` and `from_ron` return; `PluralCategory`, `LocIssue`, `LocIssueKind`, `LocSeverity`, `lint_tables`.
    - Unchanged signatures, because #1110 and the settings screen rely on them: `Strings::locale() -> &str` (now the normalised tag), `format`, `get`, `revision`, `take_missing() -> Vec<LocKey>`, `set_locale`, `set_pseudo`, `audit`, `StringTable::new`, `get`, `insert`, `TextSource::resolve`.
    - The revision still rises on table add, locale change and pseudo change.

11. **Tests.**
    - `euc_ui_core`:
      - `mf2_simple_messages_and_escapes`
      - `mf2_rejects_bad_syntax_without_panic` (also fed by the existing `fuzz_decoders`)
      - `mf2_legacy_placeholder_is_an_error`
      - `plural_categories_for_the_ten_locales` (CLDR samples per locale: ru 1, 2, 5, 21; ar 0, 1, 2, 3, 11, 100; fr 0 and 1 one; ja other)
      - `plural_select_uses_visible_fraction_digits` (en 1 against 1.0)
      - `ordinal_select_in_english`
      - `exact_number_keys_beat_categories`
      - `string_select_for_gender`
      - `number_formatting_follows_the_locale` (en, de, fr's U+202F, ar and `ar-u-nu-latn`)
      - `unannotated_placeholders_format_as_before`
      - `missing_argument_draws_fallback_and_is_reported`
      - `locale_tags_normalise_and_fall_back_through_cldr_parents`
      - `keys_served_from_the_fallback_table_are_reported_missing`
      - `pseudo_expanded_leaves_arguments_alone`
      - `rich_entries_read_with_comment_and_max_chars`
      - `lint_finds_each_issue_kind`
      - the existing `lookup_formats_switches_and_reports_missing`, updated in one place: `menu.quit`, served from the fallback, is now reported too.
    - `euc_ui`:
      - `engine_strings_are_valid_messages` (browser, touch and sample tables)
      - `locale_switch_relabels_the_sample_menu_and_browser` (no restart, `take_missing` empty)
      - `pseudo_loc_setting_is_read_and_applied`
    - `euc_settings`: `catalogue_strings_are_valid_messages`.
    - `xtask`: `loc_check_passes_on_the_fixtures` and `loc_check_fails_on_a_missing_key` (scratch folder per VER-35).

12. **BiDi, shaping and line breaking: none in UI-11.**
    - swash already shapes complex scripts: OpenType GSUB and GPOS, Arabic joining and the Universal Shaping Engine. It also gives bidi classes and UAX #14 boundaries, but only on Unicode 13 data and with no BiDi resolution.
    - What is missing is the engine side: itemising runs by script and bidi level, passing script, direction and language to the shaper, and reordering lines.
    - UI-32 does that work with:
      - `unicode-bidi` 0.3, `default-features = false`, fed by `icu_properties`' `unicode_bidi` feature (its `BidiDataSource` impl), so there is one Unicode version;
      - `icu_segmenter` 2.4 `LineSegmenter` for non-complex scripts, with CSS strictness for Japanese and keep-all for Korean;
      - `icu_locale`'s `LocaleDirectionality`;
      - swash kept as the shaper.
    - `harfrust` (MIT) is the named fallback only if swash fails UI-32's Arabic fixtures or `bench_shape`. `unicode-linebreak` is not used.

13. **Settings.** No new key. `ui.pseudo_loc` gets `live: true` (point 6). `ui.locale` stays live; its help still promises the operating system's language, and UI-36 makes that true (the settings file gets a comment saying so).

14. **Docs in the same PR.**
    - Spec: a "Built (messages and locales, UI-11, review)" paragraph in Implementation status, and Still to do trimmed to match.
    - Spec, open-source table: the `icu4x` row becomes "approved (delegated), reviews/ui11-ruling.md", and the licence-flags paragraph says the same.
    - Spec, Data formats: the per-locale folder layout. Performance budgets: the row in point 8.
    - Build spec: UI-11 rewritten as below, the follow-ups filed, and UI-13 depending on UI-11 and UI-32.
    - `progress.md`: the ui-runtime row.
    - `docs/guide/ui.md`: a "Translate my game's text" section (folders, MF2 plurals, numbers, gender, pseudo-locale, `loc-check`, game-provided fonts).
    - The make-a-game skill's UI step names `loc-check`.
    - No Open section is marked Decided, including the world-space draw-list question.

15. **Done when.**
    - `cargo test -p euc_ui_core -p euc_ui -p euc_settings`
    - `cargo test -p xtask loc_check`
    - `cargo run -p xtask -- loc-check --strings crates/gameplay/euc_ui_core/tests/fixtures/strings`
    - `cargo run -p xtask -- loc-keys`
    - `cargo run -p xtask -- check-settings`
    - `cargo run -p xtask -- budgets-sync --check`
    - `cargo run -p xtask -- check-server`
    - `cargo clippy -p euc_ui --target wasm32-unknown-unknown -- -D warnings`
    - `cargo test -p euc_ui_core --release --test bench_locale_switch -- --ignored`, with the result in the PR
    - last, `cargo run -p xtask -- ci` with cargo-deny run.

    **Review:** ICU types stay private; every engine string parses; the deny bans; the baseline row; the HUD allocation test unchanged.

16. **Must-nots.**
    - Status goes to `review` only.
    - No Open section marked Decided.
    - No game's text, fonts or tables.
    - No BiDi or shaping change.
    - No `:datetime`.
    - No new font.
    - No `.mloc`.
    - No `icu_*` type in a public signature.
    - No change to the unchanged signatures in point 10.

## Replacement text for UI-11 (build spec)

> ### UI-11 Messages and locales (MessageFormat 2, plurals, numbers, missing-key lint)
> | P5 | L | UI-10 | todo |
> **Goal.** Messages in ten languages with correct plurals, numbers and selects, locale fallback through CLDR parents, a live pseudo-locale, a missing-key lint a game's build can run, and the locale-switch budget measured. Ruling: reviews/ui11-ruling.md (points 2 to 11 are the API, data and tests). **Read first.** That ruling; spec Localisation pipeline, Data formats, Performance budgets, UI-D6 and UI-D7; `euc_ui_core/src/loc.rs`; REFL-06. **Done when.** Ruling point 15. **Review.** Ruling point 15, plus: when UI-12 has merged, accessibility names re-resolve on a locale switch, and `A11yUpdate::language` is the normalised tag.

## Follow-ups (file in this PR, after the last WP in the file; UI-28 to UI-31 belong to #1110)

- **UI-32** (P5, L, UI-11) BiDi, scripts and line breaking:
  - the crates in point 12;
  - runs by bidi level, script and font, with script, direction and language passed to swash, and bracket mirroring in RTL runs;
  - line reordering, and `start`/`end` alignment by base direction;
  - `TextSystem::set_locale_fonts(locale, &[FontId])` chains;
  - the layout cache keyed by language and direction;
  - `PseudoLoc::Rtl` (ar-XB style);
  - `bench_shape` (its Latin and Arabic rows);
  - the test fonts in point 9;
  - the reading direction on `AccessibilityNode` if UI-12 has merged.
  - Gate: the Arabic, Japanese and Korean fixtures draw with no missing glyphs, plus new goldens. Person check: the goldens, and an Arabic reader on the fixtures.
- **UI-33** (P5, M, UI-32) Right-to-left layout:
  - the root's direction mirrors flex rows, start and end edges, insets, spatial navigation's left and right, and HUD anchors;
  - `direction: ltr` opts a subtree out (maps, media icons);
  - pseudo-RTL passes layout on the sample menu, HUD and session browser (the Definition of done line).
- **UI-34** (P5, M, UI-11) Cooked tables and translators:
  - `.mloc` as the spec gives it, with zstd through `euc_compress`;
  - an asset-pipeline processor that runs `LocKeySet` and `lint_tables` at cook time;
  - XLIFF 2.0 and PO import and export (crate or in-house, decided then);
  - per-locale streaming;
  - per-locale CLDR blob data if UI-11's size note asks for it.
- **UI-35** (P5, M, UI-11) Localisation agent tools: `ui_loc_audit {locale}` (missing keys, text overflowing its box, missing glyphs) and `ui_set_locale {locale}` returning ms, in `euc_ui`'s `tools` feature.
- **UI-36** (P5, S, UI-11) The operating system's language: `euc_platform::preferred_locales()` (desktop through `sys-locale` or the OS calls, decided then; the browser's `navigator.languages`), matched against the loaded tables when `ui.locale` is empty.
- **UI-37** (P6, M, UI-11) Dates, times and money: `:datetime`, `:date` and `:time` through `icu_datetime`, and `:currency` (crate decided then).
- **UI-38** (P7, M, UI-32) Scripts beyond the ten: Thai, Lao, Khmer and Myanmar line breaking (ICU4X's LSTM or dictionary data, with its size decided then), Indic checks, colour emoji, hyphenation.

## Overlap with #1110 (UI-12)

- Both PRs touch `euc_ui_core/src/lib.rs` re-exports, `deny.toml`'s ban list, AGENTS.md "Licences", the ui-runtime spec's Implementation status, `progress.md` and the settings file (different keys). Whichever lands second rebases; neither changes the other's lines.
- UI-12 reads `Strings::locale()`, `TextSource::resolve` and the strings revision. UI-11 keeps all three, and UI-12's `a11y_locale_switch_renames_nodes` must still pass after the rebase.
- Per UI-12's ruling point 11, text direction on `AccessibilityNode` is UI-32's. Numbering starts at UI-32 because UI-28 to UI-31 are #1110's.

## For Ollie on return (not blocking)

Unicode-3.0 has been on `deny.toml`'s allow list since the first version, but README §7.2's list does not name it. I treated the allow list as the policy and approved ICU4X on that basis. If you want §7.2 to name Unicode-3.0, or want this approval reversed, UI-11 is the only crate user so far.
