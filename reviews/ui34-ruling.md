# UI-34 ruling: cooked tables, and translators' files as their own package

Decision Maker for Ollie (delegated), 2026-12-23. **Model: this ruling was made by Claude Opus 5.6 (`claude-opus-5-6`).** Ollie's instruction names Opus 5.5 at high effort; this session could not select that model, and I cannot see or confirm the effort level I ran at.

Read at origin/main `8e78c65`: AGENTS.md; build README rules and §7.2; UI-11, UI-32 to UI-37; reviews/ui11-ruling.md; the ui-runtime spec (Localisation pipeline, Data formats) and settings; `euc_ui_core::loc`; `xtask/src/loc_check.rs`; `euc_asset_pipeline` (`importer_for`, `content.rs`, `generate.rs`), `euc_compress`, `euc_ddc`, `layers.ron`; `deny.toml`. Size and dependency probes were built in /tmp.

**Decision: split in two, and build both. UI-34 is the cooked table, its command and loading one language at a time. The new UI-40 is XLIFF 2.0 and PO. CLDR blob data is not wanted. One crate gets its first direct use (`quick-xml`, MIT, already in the lock). No licence is new, and nothing here needs Ollie.**

## Why split, and what changes from the outline

1. **Two packages.** They share no format and have different users (a build, a translator). Each is an M; together they are an L with two unrelated reviews.
2. **The cook step cannot be an asset-pipeline processor.** `euc_asset_pipeline` is L1; messages, `lint_tables` and ICU are in `euc_ui_core`, L4. Moving localisation down to L0 or L1 to satisfy a build step would put ICU under the server-safe crates. So it follows `.voxbaked` and `.tilechunks`: a tool crate above writes the file, and the pipeline packs it as it is. A `SourceGenerator` does not fit either: it reads only `content/`, and a game's strings are beside it.
3. **No zstd inside `.mloc`.** The spec says "zstd per page". The `.mpak` already compresses every block with zstd, so the inner layer would cost a second decode and save nothing. It would also give `euc_ui_core` a dependency on `euc_compress`. The spec line changes.
4. **No per-page streaming.** A language is one read. 10,000 strings of 60 bytes are about 760 KB with the index, before compression. "Per-locale streaming" means: load the current language and the source, not all ten.
5. **No CLDR blob.** Measured today: plural rules, decimal symbols and fallback parents for **every** locale are 94,780 bytes of wasm together, code included, 36,544 gzipped (`opt-level = "s"`, LTO, stripped, formatter code linked and called). UI-11's note only measured a fixture that links none of it. The threshold was 1 MB. Close the question; UI-37 asks it again for dates, which are larger.

---

# UI-34 Cooked tables, one language at a time

**P5, M, depends on UI-11 and UI-36. One PR.**

## 1. Crates

- `euc_ui_core::loc` gains `cooked.rs` (encode and decode) and `locales.rs` (the catalogue and switching). No new dependency.
- New crate **`euc_loc_tools`** in `engine/crates/gameplay/`, side `tool`, `ships = false`, L4, `unsafe_code = "forbid"`. Dependencies: `euc_ui_core`, `euc_reflect`, `ron`, `serde`, `thiserror`. A `peers` edge `("euc_loc_tools", "euc_ui_core")`, named in the ui-runtime spec's crate list. `layers.ron` is a protected area: I approve this row and edge under the delegation, as UI-11's ruling did for its baseline row; the PR says so, so a person can reverse it.
- `xtask` depends on it. `loc_check.rs`'s folder reading moves there; `loc-check`'s output and exit codes do not change.
- `euc_asset_pipeline`: `AssetFormat::LocTable` (`.mloc`, "String table"), `LOC_TABLE_IMPORTER_VERSION = 1`, an `importer_for` row, `types::LOC_TABLE = "euc.ui.loc_table"` in `euc_asset_db`, packed as it is; `Content::read` accepts it. Copy every place `TileChunks` appears.

## 2. The `.mloc` format, version 1

Little-endian, no padding, read with bounds-checked slices.

| Part | Bytes |
|---|---|
| magic `MLOC` | 4 |
| version `u16` = 1; flags `u16`: bit 0 = ids present, others must be 0 | 4 |
| `count: u32`, `tag_len: u32`, `text_len: u32`, `ids_len: u32` | 16 |
| the normalised BCP-47 tag, UTF-8 | `tag_len` |
| index: `count` × (`key: u64`, `offset: u32`, `len: u32`), keys strictly ascending | 16 × count |
| MessageFormat 2 texts, UTF-8 | `text_len` |
| with bit 0: `count` × (`offset: u32`, `len: u32`), then the ids, UTF-8 | 8 × count + `ids_len` |

- Limits: 64 MiB in all, 1,000,000 strings, 64 KiB a message. Lengths must add up to the file exactly; offsets are in range, on character boundaries, and in index order with no gap.
- Texts are source text, parsed on load, so `format` still never parses, and the format does not freeze the parser's internals.
- Comments, contexts and `max_chars` are never written. Ids are left out by default: they name unreleased content and add size. `--ids` keeps them for playtest builds.
- The same tables give the same bytes, whatever the file order.

## 3. API (binding), `euc_ui_core::loc`, re-exported by `euc_ui`

```rust
impl StringTable {
    pub fn to_mloc(&self, ids: bool) -> Result<Vec<u8>, UiError>;
    pub fn from_mloc(bytes: &[u8]) -> Result<StringTable, UiError>;
}
impl Strings { pub fn remove(&mut self, locale: &str) -> Option<StringTable>; }

pub struct LocaleInfo { pub tag: String, pub name: String, pub strings: u32, pub bytes: u32 }
pub struct LocaleSet { /* source tag, locales */ }
impl LocaleSet {
    pub fn from_ron(text: &str) -> Result<Self, UiError>;
    pub fn source(&self) -> &str;
    pub fn locales(&self) -> &[LocaleInfo];
    pub fn switch<E: From<UiError>>(&self, strings: &mut Strings, wanted: &str,
        read: &mut dyn FnMut(&str) -> Result<Vec<u8>, E>) -> Result<bool, E>;
}
```

- `UiError` gains `CookedTable(String)`. A bad file is an error naming what was wrong, never a panic. With ids present, each must hash to its key. A key with no known id still draws `⟦hex⟧`, as now.
- `remove` never removes the fallback or a table the current chain reads (`None`), and raises the revision when it removes one.
- `switch` normalises `wanted` (empty is the source), finds its CLDR chain among the set's tags, and reads the tables not yet loaded, the source first (it is the fallback), as `<tag>.mloc`. Only when **all** reads succeed does it add them, call `set_locale` and remove the tables no longer needed. So an error, the browser's `IoError::Pending` included, changes nothing: the caller keeps the old language and calls again next frame. `Ok(true)` means it switched, `Ok(false)` that it was already there. A tag with no chain is `UnknownLocale`.
- **With UI-36.** That package matches the system's languages against the tables it can see. Here only one or two are loaded, so call UI-36's matching function with `locales()`' tags, not `Strings::locales()`. If UI-36 landed with a method that reads only loaded tables, split out a function taking `&[&str]`; do not write a second matcher.
- The engine does not call `switch` for the game: a game reads through its own `Content`, before `UiSettings::apply`. `from_ron` tables keep working in development and in small games.

## 4. The command

`cargo run -p xtask -- loc-cook --strings <dir> --out <game>/content/loc [--rust <dir>]… [--source en] [--ids] [--allow-missing <tag>]… [--name <tag>=<name>]…`

- `euc_loc_tools::cook(&CookInput) -> Result<CookOutput, CookError>` does the work without touching files: one table per locale from its sorted `*.ron`, `LocKeySet` over every id (a collision is an error), `lint_tables`, then `to_mloc`. Code ids are passed in by `xtask`, as `loc-check` does, because the scanner is in an L6 crate.
- Any lint error stops it before a byte is written, exit 1. `--allow-missing <tag>` turns that locale's `MissingKey` into a warning, for a language still being translated; it never excuses the source.
- It writes `<tag>.mloc` for each, and `locales.ron`: `(source: "en", locales: [(tag: "en", name: "English", strings: 512, bytes: 30210), …])`. `name` is the language's own name for a language menu: from `--name`, else the string `locale.name` in that locale's table, else the tag.
- Files are written only when their bytes change, through a temporary file and a rename. An `.mloc` in `--out` for a locale that no longer exists is reported, not deleted.

## 5. Settings, budgets

- No setting. The options belong to a command.
- `bench_locale_switch` also measures the cold switch from `.mloc`. No new budget row; the number goes in the PR. It must not be slower than RON.

## 6. Tests

- `euc_ui_core/tests/cooked.rs`: `mloc_round_trips_every_fixture_locale`, `mloc_bytes_do_not_depend_on_insert_order`, `mloc_leaves_out_comments_and_ids`, `mloc_with_ids_names_missing_keys`, `mloc_rejects_each_malformed_part` (every truncation length; bad magic, version, flags; unsorted and duplicate keys; bad offsets; non-UTF-8; trailing bytes), `mloc_golden_v1` (exact bytes of a three-string table, written in the test). An `mloc` target in the crate's `fuzz_decoders`.
- `euc_ui_core/tests/locales.rs`: `switch_loads_the_language_and_the_source_only`, `switch_unloads_the_old_language`, `a_failed_or_pending_read_changes_nothing`, `switch_reads_a_parent_locale`, `an_unknown_locale_is_an_error`, `the_fallback_cannot_be_removed`.
- `euc_loc_tools`: `cook_writes_a_table_per_locale_and_the_index`, `cook_stops_on_a_lint_error_and_writes_nothing`, `allow_missing_excuses_one_locale_but_not_the_source`, `an_unchanged_cook_writes_nothing`.
- `euc_asset_pipeline`: `a_string_table_is_packed_as_it_is` (cook, package, `Content::read`, `StringTable::from_mloc` in `euc_loc_tools`' dev test, since the pipeline cannot see L4).
- `xtask`: `loc_cook_builds_the_fixtures`; the `loc_check_*` tests pass unchanged.
- Generated strings or `fixture.*` only.

## 7. Done when

- `cargo test -p euc_ui_core -p euc_ui -p euc_loc_tools -p euc_asset_db -p euc_asset_pipeline`
- `cargo test -p xtask loc_`
- `cargo run -p xtask -- loc-cook --strings crates/gameplay/euc_ui_core/tests/fixtures/strings --out <scratch>/loc`
- `cargo run -p xtask -- loc-check --strings crates/gameplay/euc_ui_core/tests/fixtures/strings`, `check-deps`, `check-server`, `check-settings`
- `cargo clippy -p euc_ui --target wasm32-unknown-unknown -- -D warnings`
- `cargo test -p euc_ui_core --release --test bench_locale_switch -- --ignored`, result in the PR
- last, `cargo run -p xtask -- ci` with cargo-deny run.

**Review.** The decoder on hostile bytes; `switch` is all or nothing; no `icu_*` type public; no cooked file or game text committed; `loc-check` unchanged.

## 8. Docs

ui-runtime spec: Implementation status, Still to do, the crate list, the String tables line of Data formats ("cooked `loc/<tag>.mloc`: a sorted `(LocKey u64, offset, len)` index and UTF-8 messages, compressed by the package; `loc/locales.ron` lists the languages"), and Localisation pipeline ("one table per locale", not "per locale per package"). Asset-pipeline spec: the format row. `progress.md`: both rows. `docs/guide/ui.md`, "Translate my game's text": the command, `LocaleSet::switch` with the pending case, ignoring `content/loc/` in git, a language menu from `locales()`. The make-a-game skill's order of work: `loc-cook` before `eucalyptus-cook`. `docs/agents.md` if it lists xtask commands. Copy this ruling to `reviews/ui34-ruling.md`, and file UI-40 as below. No Open section is marked Decided.

**Person checks.** Only this: Person check: the `layers.ron` row (protected area). The rest is tested.

**Must-nots.** No MF2 grammar change. No table per feature or package. No fonts per locale. No translator formats (UI-40). No change to the signatures UI-11 fixed.

---

# UI-40 Translators' files: XLIFF 2.0 and PO

**P5, M, depends on UI-34. One PR.** Take the next free id if UI-40 is used by then.

## 1. Crates and formats

- Everything is in `euc_loc_tools` (`exchange.rs`, `xliff.rs`, `po.rs`). Nothing ships in a game.
- **XLIFF 2.0**: in-house mapping over **`quick-xml`** at the version already in the lock (0.41; MIT), `default-features = false`, as a `[workspace.dependencies]` entry, with a `deny.toml` ban, wrappers `["euc_loc_tools", "wayland-scanner"]` and any other parent `cargo tree -i quick-xml --target all` shows, reason "UI-40: XLIFF only". 0.43 came out three days ago and would be a second copy.
- **PO**: in-house, about 250 lines.
- Rejected: `xliff` (an alpha from 2020, on quick-xml 0.17); `polib` 0.3 (MIT, sound, but we use no gettext plurals and would still write the mapping); `ferrocat` 4 (a whole catalogue engine on its fourth breaking major); `langcodec` (Apple and Android formats).
- XLIFF stays at 2.0. XLIFF 2.2 (Committee Specification, 2025-03-13) adds a plural, gender and select module, but Weblate and Crowdin document 2.0. The group per message below has the same shape, so moving later is small.

## 2. What a translator sees

- Each message becomes **units**. A message with no `.match` is one. A message with `.match` is one unit per combination of keys: for a plural or ordinal selector, the **target** language's CLDR categories except `other`, plus `*`, plus any exact numbers used; for a string selector, its keys plus `*`. So Russian shows `one`, `few`, `many` and `*` although English has two.
- A unit's source text is the source variant for those keys, or its `*` variant. Its current translation is the target variant for those keys; for a category the target does not name, its `*` variant; for an exact number the target does not have, empty.
- More than 64 combinations: one unit holding the whole message as MF2 text, marked `[raw]`.
- The unit's name is the id, then the keys: `shop.items [few]`, `reply.sent [female one]`.
- `comment`, `context` and `max_chars` go with every unit. Exact numbers and categories get a generated note ("used for 2, 3, 4, 22").

**XLIFF.** One file per target language. A `<file>` per source file (`id` its name, `original` its path); a `<group type="euc:select" name="<id>">` per message with `.match`; `<unit id="<id>:<n>" name="…">`, plain `<unit id="<id>">` otherwise. Notes have `category` `comment`, `context`, `max-chars`, `keys`. A placeholder is `<ph id="1" equiv="count" disp="{$count :integer}"/>`, so it cannot be mistyped. `state` is `initial` or `translated`. `xml:space="preserve"` on the root.

**PO.** One file per target language. `msgctxt` is the unit's name, `msgid` the source, `msgstr` the translation, `#.` the notes, `#:` the source file. Placeholders are MF2 text. No `msgid_plural`: gettext's plural forms are not CLDR's (Russian has three against four), so mapping them loses strings. Import refuses a file that has it, saying why.

## 3. API and commands (binding)

```rust
// euc_ui_core::loc: the smallest view of a message a tool needs
impl std::fmt::Display for Message;                        // canonical MF2; parses back equal
impl Message { pub fn parts(&self) -> MessageParts; pub fn from_parts(p: &MessageParts) -> Result<Message, LocError>; }
pub struct MessageParts { pub inputs: Vec<MessageInput>, pub selectors: Vec<usize>, pub variants: Vec<MessageVariant> }
pub struct MessageInput { pub name: String, pub function: String, pub select: SelectKind }
pub enum SelectKind { Plural, Ordinal, Exact, Text }
pub struct MessageVariant { pub keys: Vec<Option<String>>, pub pattern: Vec<PatternPart> }  // None is `*`
pub enum PatternPart { Text(String), Placeholder(String) }
pub fn plural_categories(locale: &str, ordinal: bool) -> Vec<PluralCategory>;

// euc_loc_tools
pub enum ExchangeFormat { Xliff, Po }
pub fn export(source: &LocaleFiles, target: &LocaleFiles, format: ExchangeFormat) -> Result<String, ExchangeError>;
pub fn import(source: &LocaleFiles, target: &LocaleFiles, text: &str, format: ExchangeFormat, options: &ImportOptions) -> Result<Import, ExchangeError>;
```

- A message with no `.match` has one variant with no keys. `LocaleFiles` is a locale's tables by file name. `Import` holds the new target files and a list of `ImportIssue { name, kind, severity }`.
- `cargo run -p xtask -- loc-export --strings <dir> --locale <tag> --out <file.xlf|file.po>`
- `cargo run -p xtask -- loc-import --strings <dir> --file <file> [--allow-outdated] [--dry-run]`

**Import rules.**
- It writes only the target language's files, never the source's, with the same file split, sorted by id, in one canonical form under a "generated by loc-import" line. RON `//` comments in a target file are lost; entry fields are kept.
- Skipped, with an issue: an empty target, an XLIFF `initial` state, a PO `fuzzy` entry, and an unknown name. `Outdated` when the unit's source text or its key set is not today's (`--allow-outdated` takes it).
- A message is replaced only when its `*` unit has a translation; otherwise the old one stays (`Incomplete`).
- Errors that write nothing: a placeholder that the source message lacks, text that does not parse, a language that is not the file's, an unknown inline XLIFF element, a doubled name, `msgid_plural`.
- A dropped placeholder is a warning. After merging, `lint_tables` runs, and an error there writes nothing. Missing keys are allowed.
- These files come from outside: 64 MiB at most, UTF-8 only, no DTD (refused), only XML's five entities and character references, nesting at most 32, no path in the file is ever opened or written.

## 4. Tests

`euc_ui_core`: `every_fixture_message_prints_and_parses_back`, `parts_round_trip`. `euc_loc_tools`: for each format, `export_then_import_formats_the_same` (sample arguments, every fixture locale), `a_second_round_trip_is_byte_identical`; `russian_gets_its_own_plural_units`, `two_selectors_make_every_combination`, `too_many_combinations_fall_back_to_raw`, `notes_and_limits_reach_the_translator`, `an_outdated_source_is_skipped`, `fuzzy_empty_and_initial_are_skipped`, `an_unknown_placeholder_writes_nothing`, `a_dtd_or_entity_is_refused`, `po_with_msgid_plural_is_refused`, `the_source_locale_is_never_written`; small checked-in goldens of both formats from `fixture.*`; `xliff_import` and `po_import` fuzz targets. `xtask`: `loc_export_and_import_the_fixtures`.

## 5. Done when

`cargo test -p euc_ui_core -p euc_loc_tools`; `cargo test -p xtask loc_`; both commands on the fixtures with `git diff --exit-code` after an export and `--dry-run` import; `check-deps`; `check-server`; last, `cargo run -p xtask -- ci` with cargo-deny run. The PR records one `xmllint --schema` run of the exported golden against OASIS' `xliff_core_2.0.xsd` (do not commit the schema).

**Review.** No path or entity from a file reaches the disk; the source is never written; plural units for ar and ru; `quick-xml` reaches no shipped crate.

**Settings.** None. **Docs.** Spec (Implementation status, Data formats), `progress.md`, the guide's "Send text to translators" section, `reviews/ui34-ruling.md` already covers this.

**Person check.** The XLIFF opens in Weblate or Crowdin, and the PO in Poedit, with notes and placeholders shown, and an edited file imports back. This needs whichever free tool or trial Ollie already uses. **It is a check, not a condition of building, and it does not need a new account**: Poedit alone, a free desktop program, covers the PO half.

---

## Conflicts and order

Another agent is building UI-35 and UI-36 now.

| File | UI-35/UI-36 | UI-34 / UI-40 |
|---|---|---|
| `euc_ui_core/src/loc/mod.rs` | the matcher for an empty `ui.locale`; perhaps audit helpers | `remove`, `mod` lines, re-exports / `plural_categories` |
| `euc_ui_core/src/loc/mf2.rs` | not expected | UI-40 only |
| `euc_ui/src/lib.rs` | `UiSettings::apply` | re-exports |
| `xtask/src/loc_check.rs`, `main.rs` | perhaps | reading moves out; new commands |
| spec, `progress.md`, `docs/guide/ui.md` | their paragraphs | ours |

**Order: UI-35 and UI-36, then UI-34, then UI-40.** UI-34 depends on UI-36's matcher, so it should not start before that is on main. UI-31 can run beside UI-34 (reviews/ui31-ruling.md). UI-32 also edits `loc/mod.rs` (`PseudoLoc::Rtl`); it is a few lines, so whichever lands second rebases. UI-37 adds functions to `mf2.rs` and must keep `Display` and `parts` exact; add that to its Scope when filing UI-40.

**Sources.** <https://docs.weblate.org/en/latest/formats/xliff2.html>, <https://store.crowdin.com/xliff2.0>, <https://docs.oasis-open.org/xliff/xliff-core/v2.2/xliff-core-v2.2-part1.html>, <https://crates.io/crates/quick-xml>, <https://crates.io/crates/xliff>, <https://crates.io/crates/polib>, <https://crates.io/crates/ferrocat>.
