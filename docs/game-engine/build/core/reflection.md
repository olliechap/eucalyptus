# Reflection build spec (`euc_reflect`)

| | |
|---|---|
| Module spec | [core/reflection.md](../../modules/core/reflection.md) |
| Crates | `euc_reflect` (L0); `euc_reflect_macros` is specified, not built |
| Level now | v1 partial |
| Next level | type registry and `#[derive(Reflect)]` (M1), replication attributes (P3b), migrations and `LocKey` (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (674 lines): `trait Reflect { type_name, to_value, from_value }` with impls for
  primitives; `Value` (including `I64`, `F64`, `Enum`, `Struct { name, fields }`); the declarative
  `derive_reflect!` macro (structs with named fields only; used once in the workspace); binary codec
  that rejects hostile input; RON and JSON; `CVarRegistry`; `json_schema`.
- `src/patch.rs` (958 lines): `Patch`, diff, apply, invert; editor undo uses it.
- `src/settings.rs` (1,554 lines): the module settings catalogue types the studio and xtask read.
- `src/loc.rs`: a `LocKey` stub.
- **Missing:** a type registry (`TypeInfo` with fields and attributes), a proc-macro derive, enum and
  tuple-struct support, field attributes (`EditorHint`, `#[save]`, `#[replicated]`), migrations,
  `#[script_api]`, function reflection. Settings: 2 keys, none live.

## Work packages

### REFL-01 Type registry

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Every reflected type can describe itself (kind, fields, field types, attributes) without a
value, so the editor, agents, saves and replication can enumerate fields.

**Read first.** Module spec [Public API sketch](../../modules/core/reflection.md#public-api-sketch)
(`TypeInfo`, `FieldInfo`, `Attr`), task slicing step 1.

**Change.** New `src/registry.rs`; `Reflect` gains an associated function with a default so existing
impls compile.

**API.**

```rust
pub enum TypeKind { Primitive, Struct, TupleStruct, Enum, List, Map, Option }
pub struct FieldInfo { pub name: &'static str, pub type_name: &'static str, pub attrs: &'static [Attr] }
pub struct VariantInfo { pub name: &'static str, pub fields: &'static [FieldInfo] }
pub struct TypeInfo { pub name: &'static str, pub kind: TypeKind, pub fields: &'static [FieldInfo], pub variants: &'static [VariantInfo], pub attrs: &'static [Attr] }
pub struct Attr { pub key: &'static str, pub value: Option<&'static str> } // opaque: modules interpret their own keys
pub trait Reflect: Sized {
    fn type_name(&self) -> &'static str;
    fn to_value(&self) -> Value;
    fn from_value(value: &Value) -> Result<Self, ReflectError>;
    fn type_info() -> &'static TypeInfo where Self: Sized { &OPAQUE_INFO } // default
}
pub struct TypeRegistry { /* BTreeMap<&'static str, &'static TypeInfo> */ }
impl TypeRegistry { pub fn register<T: Reflect>(&mut self); pub fn get(&self, name: &str) -> Option<&'static TypeInfo>; pub fn iter(&self) -> impl Iterator<Item = &'static TypeInfo>; }
```

**Tests.** `registry_lists_registered_types_in_path_order` (renamed from `…_in_name_order` by ECS-22, which keys the registry by `TypeInfo::path`), `primitive_type_info`,
`duplicate_registration_is_idempotent`.

**Done when.** `cargo test -p euc_reflect`; `cargo build --workspace`; `cargo run -p xtask -- ci`.

**Review.** Ordering by name (`BTreeMap`), so dumps are stable across links (task slicing step 2 gate).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A9; record `reviews/done-sweep/REFL-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REFL-02 `#[derive(Reflect)]`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | REFL-01 | done |

**Goal.** `#[derive(Reflect)]` works for structs with named fields, tuple structs, unit structs and
enums with any variant shape, generates `TypeInfo`, and carries field attributes through.

**Read first.** Module spec task slicing step 2; `derive_reflect!` in `src/lib.rs`;
`euc_verify_harness_macros` for the workspace's proc-macro conventions.

**Change.** New crate `engine/crates/core/euc_reflect_macros` (`proc-macro = true`) using `syn` 2,
`quote` and `proc-macro2` (MIT or Apache-2.0) added to `[workspace.dependencies]`. Add it to
`engine/Cargo.toml` members, to `LAYERS` at 0, and `("euc_reflect", "euc_reflect_macros")` to
`PEERS` (both specs name the crate). `euc_reflect` re-exports the derive.

**API.**

```rust
#[derive(Reflect)]
#[reflect(attr(save))]                      // type attribute, any key=value
struct Health {
    #[reflect(attr(range = "0..=1000"), attr(unit = "hp"))] current: u32,
    #[reflect(skip)] cached: f32,            // must be Default
    #[reflect(default)] regen: f32,          // missing in input → Default
    #[reflect(rename = "max")] maximum: u32,
}
```

**Steps.**
1. Structs, then tuple and unit structs, then enums (`Value::Enum { variant, fields }`).
2. Generic types get `T: Reflect` bounds on every type parameter.
3. Compile errors name the field and the attribute (agents read them): use `syn::Error::new_spanned`.
4. Replace the one `derive_reflect!` use and keep the macro as a deprecated alias for one release.

**Tests.** In `euc_reflect/tests/derive.rs`: round trips for each shape; `skip_uses_default`;
`default_fills_missing`; `rename_changes_value_name`; `type_info_lists_fields_and_attrs`;
`generic_struct_round_trip`. Compile-fail cases as doc tests with `compile_fail` (unknown attribute,
skip on a non-Default field).

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`; `cargo deny check licenses` if installed.

**Review.** Value layout for existing types unchanged (binary goldens still match).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A2, with the architect's sign-off (delegated) for the `euc_reflect_macros` row and the `("euc_reflect", "euc_reflect_macros")` edge (`engine/layers.ron`:14, :225), and REFL-12 filed; record `reviews/done-sweep/REFL-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REFL-03 Editor hints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | REFL-02 | done |

**Goal.** Fields carry typed editor hints (range, step, unit, tooltip, hidden, read-only) that the
studio's inspector and the JSON schema use. This is the P2 debt.

**API.** `pub enum EditorHint { Range { min: f64, max: f64 }, Step(f64), Unit(&'static str), Tooltip(&'static str), Hidden, ReadOnly }`
and `impl FieldInfo { pub fn hints(&self) -> impl Iterator<Item = EditorHint> + '_; }` parsed from
`#[reflect(hint(...))]`.

**Tests.** `hints_parsed_from_attributes`, `json_schema_has_minimum_and_maximum`.

**Done when.** `cargo test -p euc_reflect`; `cargo run -p xtask -- ci`.

**Review.** The studio's inspector change is SHELL-03's, not this WP's.

**Fixed in the done sweep** (`reviews/done-sweep/batch16-ruling-b.md` B7): a hint number too
large for an `f64` (`range(max = 1e400)`, `step = 1e309`, an over-long integer) parsed as infinite
and made the derive panic in `f64_suffixed`. `parse_number` now refuses it with an error naming
the field. Test: `a_hint_number_too_large_for_an_f64_is_an_error` (`euc_reflect_macros`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch16-ruling-b.md` B7, with B7 fixed in #555 (69e9ce42) and cleared by the Decision Maker, merged as 90155bad; record `reviews/done-sweep/REFL-03.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the fix was read at #555's head, merged as 90155bad). Every dependency is `done`.

### REFL-04 Replication attributes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | REFL-02 | done |

**Goal.** Confirm the opaque `Attr` path carries `#[replicated]` and per-field quantiser profiles to
the replication registry without a second parser.

**Read first.** Module spec [Evolution path](../../modules/core/reflection.md#evolution-path) v1.x;
replication spec's `#[replicated]` section; REPL-02.

Chosen by a design review on 2026-10-29: `#[replicated]` is a helper of replication's
`#[derive(Replicated)]`, which Reflect reads but does not declare; `#[net]` is declared by Reflect;
values are canonical text in the reflection spec's attribute value grammar.

**Tests.** `tests/replication_attrs.rs`: `net_attrs_reach_field_info`, `values_are_canonical`,
`whitespace_does_not_change_attrs`, `net_on_tuple_and_variant_fields`, `reflection_stays_ignorant`,
`no_key_collision`, `value_shape_unchanged`. Unit tests in `euc_reflect_macros` for the
`replicated` keys and marker and the placement and grammar errors. `compile_fail` doctests on
`euc_reflect::Reflect` for each rejected form, for `#[replicated]` without
`derive(Replicated)`, and for a reflect `attr` key named `replicated`. The compiled fixture with
`replicated.*` keys moves to REPL-02.

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros`; `cargo run -p xtask -- ci`.

**Review.** Reflection stays ignorant of what the keys mean.

**Built.** `euc_reflect_macros/src/foreign.rs` reads `#[replicated]` and `#[net]` in one pass with
`#[reflect(attr(..))]`, in source order, and stores canonical text values; `replicated` and `net`
are reserved as reflect `attr` keys.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A6 (sample, passed); record `reviews/done-sweep/REFL-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REFL-05 Migrations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REFL-02 | done |

**Goal.** A reflected type has a version, a change that old data cannot load through has a
registered migration from each older version, and data stored with its versions loads through
the chain. A missing step is an error, never a silent drop.

**Read first.** Module spec: What to build item 8, "Versioning", the `Migration` sketch, the
errors `MissingMigration` and `FutureVersion`, REFL-D3, Testing (the migration row), invariant
"a missing migration is a hard error". `euc_reflect/src/lib.rs` (`Value`, `to_binary`,
`from_binary`, `ReflectError`), `registry.rs` (`TypeInfo`, `TypeRegistry`),
`euc_reflect_macros/src/lib.rs` (`type_attrs`).

**Change.** `euc_reflect`: `src/migrate.rs` (new), `src/registry.rs` (`TypeInfo::version`,
`FieldInfo::type_info`), `src/lib.rs` (errors, exports), `tests/migrations.rs`,
`tests/migrations_nested.rs`. `euc_reflect_macros`: `version = N` on a type, and each field's
type recorded in its `FieldInfo`.

**API.**

```rust
// #[reflect(version = N)] on a type; 1 without it.
pub struct TypeInfo { /* ... */ pub version: u16 }
impl TypeInfo { pub const fn with_version(self, version: u16) -> Self; }

// A field's own type, from the derive: how the versioned walk finds a nested type.
pub struct FieldInfo { /* ... */
    pub type_info: Option<fn() -> &'static TypeInfo>,
    pub type_unrecorded: bool,                       // derived, names a generic parameter
}
impl FieldInfo {
    pub const fn with_type_info(self, type_info: fn() -> &'static TypeInfo) -> Self;
    pub const fn with_type_unrecorded(self) -> Self;
    pub fn field_type(&self) -> Option<&'static TypeInfo>;
}

#[non_exhaustive]
pub struct Migration {
    pub type_path: &'static str,
    pub from: u16,                                   // writes from + 1
    pub apply: fn(&mut Value) -> Result<(), ReflectError>,
    pub writes: &'static [(&'static str, u16)],      // nested values the step creates
    pub drops: &'static [&'static str],              // types whose values the step removes
}
impl Migration {
    pub const fn new(type_path: &'static str, from: u16,
        apply: fn(&mut Value) -> Result<(), ReflectError>) -> Self;
    pub const fn writes(self, writes: &'static [(&'static str, u16)]) -> Self;
    pub const fn drops(self, drops: &'static [&'static str]) -> Self;
}

pub struct MigrationSet { /* steps by (type path, from) */ }
impl MigrationSet {
    pub fn new() -> Self;
    pub fn add(&mut self, migration: Migration) -> Result<(), ReflectError>;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn missing_steps(&self, info: &TypeInfo) -> Vec<u16>;
    pub fn check(&self, registry: &TypeRegistry) -> Vec<String>;
    pub fn migrate(&self, info: &TypeInfo, from: u16, value: &mut Value) -> Result<(), ReflectError>;
}

pub const VERSIONED_MAGIC: [u8; 4] = *b"MERV";
pub const VERSIONED_FORMAT: u8 = 1;
pub fn encode_versioned(info: &'static TypeInfo, value: &Value, registry: &TypeRegistry)
    -> Result<Vec<u8>, ReflectError>;
pub fn decode_versioned(bytes: &[u8], info: &'static TypeInfo, registry: &TypeRegistry,
    migrations: &MigrationSet) -> Result<Value, ReflectError>;

// ReflectError gains
MissingMigration { type_name: String, from: u16, to: u16 },
FutureVersion { type_name: String, found: u16, current: u16 },
Migration(String),
```

**Steps.**
1. `TypeInfo::version` (1 by default) and the derive's `version = N`: one per type, never 0.
2. `MigrationSet`: a value owned by whoever loads data, not a process-wide table. `add`
   refuses a second step from the same version. `migrate` runs each step from the stored
   version to the current one; a gap is `MissingMigration`, a stored version above the
   build's is `FutureVersion`.
3. `check` is the review rule as a function: every registered type above version 1 has its
   whole chain, and no step names an unregistered type or a version the type has not reached.
4. The versioned form: magic `MERV`, format, a sorted table of `(type path, version)` for the
   root type and every versioned type nested in the fields of structs and tuple structs, then
   the value's binary encoding. A nested type is found by identity: the derive records each
   field's type in its `FieldInfo`, so how the source spells the type does not matter. Such a
   type must be registered; an unregistered one, and a derived field whose type names a generic
   parameter of its holder, are errors when writing and when loading. A field described by
   hand gives its type with `with_type_info`, or is matched to the registered paths by whole
   trailing path segments, where more than one match is an error. `decode_versioned` migrates
   the root, then walks the current layout's fields and migrates each nested type from its
   stored version. After the walk, a type the file lists at another version than the build's,
   of which no value was met, fails the load, unless a step that ran names it in `drops`.
5. A step that creates a nested value (a new field of another versioned type) names the
   version it wrote in `writes`, so that value is migrated on as the nested type changes.
   That version applies to the fields the chain added and to everything under them; a field
   that was there before the chain keeps the file's version. A step that removes a nested
   value of a versioned type names the type in `drops`.
6. A field added with `#[reflect(default)]` needs no version bump: old data loads with the
   default, as it already did.

**Tests.** `euc_reflect/tests/migrations.rs`, on a door that changed twice and holds a lock
that changed once: `the_derive_carries_the_version`, `a_v1_door_loads_through_both_steps` (the
spec's v1 → v3 fixture, against a hand-written expectation),
`a_v2_door_loads_through_the_last_step`, `a_current_door_with_an_old_lock_migrates_only_the_lock`,
`current_data_round_trips_untouched`, `a_missing_step_is_an_error_not_a_guess`,
`data_from_a_newer_build_is_refused`, `a_value_of_another_type_or_version_zero_is_refused`,
`a_migration_that_fails_stops_the_load`, `the_set_refuses_a_second_step_from_the_same_version`,
`the_check_finds_a_version_bump_without_its_migration`, `damaged_bytes_never_panic` (every
truncation and 20,000 mutations). `euc_reflect_macros`:
`a_type_takes_one_version_starting_at_one`. `euc_reflect/tests/migrations_nested.rs`, on how a
nested type is found and which version a nested value is read at:
`the_derive_records_each_fields_type_however_it_is_spelt`,
`a_qualified_or_shared_name_is_still_recorded_when_writing`,
`a_qualified_or_shared_name_is_still_migrated_when_loading`,
`a_nested_type_that_is_not_registered_is_an_error_both_ways`,
`a_hand_written_field_resolves_by_whole_trailing_segments`,
`a_hand_written_field_can_give_its_type_itself`,
`a_hand_written_field_two_types_could_answer_to_is_an_error_both_ways`,
`a_tuple_struct_is_walked_like_a_struct`,
`a_generic_field_is_refused_both_ways_and_self_is_recorded`,
`a_listed_type_below_its_version_that_no_value_was_found_for_is_refused`,
`a_step_that_removes_the_only_value_of_an_old_type_is_refused`,
`a_step_that_says_it_drops_a_type_may_remove_its_only_value`,
`a_declared_drop_counts_only_when_its_step_ran`,
`a_value_a_step_created_is_read_at_the_version_the_step_wrote`,
`a_current_value_with_old_nested_values_reads_each_at_the_files_version`.

**Settings.** None.

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros` and
`cargo run -p xtask -- ci` pass.

**Review.** No path loads old data without its chain. `decode_versioned` cannot panic or
over-allocate on any bytes. Nothing existing changes meaning: a type without `version` is at 1
and encodes as before through `to_binary`.

**Built (review).** As above. Where this differs from the
module spec, each chosen here:
- **The versioned form wraps today's `Value` encoding.** The spec's MERF (field ids, presence
  bits, a schema hash, nested blobs) is not built; `MERV` records versions beside the existing
  named-field encoding, which is what saves and cell payloads use now. When MERF is built it
  carries the same versions.
- **No process-wide registration.** The spec sketches `Migration::register`; a `MigrationSet`
  the loader owns keeps two worlds, a hot reload and tests apart, and needs no global state.
- **Nested types are found through the fields of structs and tuple structs only.** A value
  inside `Vec<T>`, `Option<T>` or an enum variant is not reached by either walk: a container's
  `TypeInfo` does not name its element type, and the walks do not enter variant payloads. Until
  REFL-14 the type that holds such a value migrates a change to it, and no format with a
  versioned type inside a container or a variant should adopt this encoding.
- **A nested type is found by identity, and must be registered** (done-sweep fix, PR #523). The
  first build matched the field's type as written in source, so a field written with a module
  path or an alias, or sharing a short name, was skipped silently. Registration is the
  precondition because `MigrationSet::check` and the check after the walk can only cover types
  the registry holds. A derived field whose type names a generic parameter of its holder is
  refused: the type's description is a `static` and cannot name the parameter.
- **The check after the walk.** A listed type at another version than the build's, of which the
  walk met no value, fails the load: a value the walk could not reach looks the same as one
  that is gone. A step that removes a value on purpose says so in `drops`, and only a step
  that ran counts.
- **`writes` on a step** is new: without it a value an old step creates could not be told
  apart from a current one. A created field is told by its name being new after the chain,
  which leaves two limits. A step that replaces a value under a field name that was already
  there is read at the file's version of the type whenever the file lists it. A created field
  whose type the step does not name in `writes` is read at the file's version, or at the
  current one when the file does not list the type, which is the wrong layout once that type's
  version goes up. Per-field `writes` (REFL-14) closes both.
- **`Migration` is `#[non_exhaustive]`**, built with `Migration::new` and the `writes` and
  `drops` builders, so a later field does not break the migrations games have written.
- Nothing calls this yet: saves (`euc_gameplay`), scenes, the ECS's snapshots and the cook
  still write unversioned values. Each adopts it in its own work package (WPART-13 is the
  first), and `check` belongs in a registry-wide test once game crates register migrations.

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): met, migrate.rs and the MERV header read in full at 32e6e6ed (reviews/refl05-pr523-review.md, F1 to F12 and Fix recheck G1 to G8)

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/refl05-pr523-review.md` F1 to F12 and Fix recheck G1 to G8, which closes `reviews/done-sweep/batch5-ruling-a.md` A2, with REFL-13 and REFL-14 off the gate; record `reviews/done-sweep/REFL-05.md`; merged in #523 (ec3f397d), with its logs `ci-logs/refl05-fix-ci-5c23e170.log`, `ci-logs/refl05-fix-dbg-5c23e170.log`, `ci-logs/refl05-fix-mutations.log` and main's full ci after it, `ci-logs/done-sweep/main-ci-adc5c164.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### REFL-06 `LocKey` hashes and the collision check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | done |

**Goal.** A localisation id names one string for the life of a game, on every platform and in
every build, and two ids that hash to one `LocKey` stop the build with both ids named. Today
`LocKey::from_id` is FNV-1a 64 over the id's bytes with no written contract, and the only
collision check is `StringTable::insert`, which runs when a game loads one locale's table: two
ids that collide where one is only named in code, or in two tables, are never seen, and a
lookup then shows the other id's text instead of the missing-key marker. This package writes
the hash down as a contract (algorithm, seed, width, input bytes), pins it with goldens,
gives the id a grammar, and adds a check over every id the engine's sources, string tables and
settings catalogue name that runs in `xtask ci` and that a game's own tooling can call over its
tables.

**Read first.** Module spec [reflection.md](../../modules/core/reflection.md): What to build
item 17 (`LocKey`), the `LocKey` sketch under Interfaces, Interface requests (`LocKey`), Task
slicing step 11. [ui-runtime.md](../../modules/gameplay/ui-runtime.md): Localisation, item 17,
and String tables under Data formats (source `strings/<feature>.ron`, cooked `.mloc` sorted by
key). `euc_reflect/src/loc.rs`; `euc_ui_core/src/loc.rs` (`StringTable::from_ron`, `insert`);
`euc_settings/src/menu.rs` (`Page::title`, `row_keys`, `source_strings`, the option keys);
`euc_knowledge` (settings catalogue loading); `xtask/src/main.rs` (`check_deps`).

**Change.** `euc_reflect`: `src/loc.rs` (the contract in docs, constants, `Display`, the id
grammar, `LocKeySet` and `LocKeyCollision`), `src/settings.rs` (the three settings-row id
builders), exports in `src/lib.rs`, `tests/loc_key_goldens.rs`. `euc_settings`: `src/menu.rs`
builds its ids with the shared builders, and page titles from literal ids. `euc_knowledge`: new
`src/loc_ids.rs` (the scan) and its export. `xtask`: a `loc-keys` command and a "loc key check"
in `check-deps`, which `ci` already runs. No saved or cooked byte changes: the hash is the one
already in use, so no version bump or migration.

**The contract.** `LocKey::from_id(id)` is 64-bit FNV-1a over the UTF-8 bytes of `id`, as
given: offset basis (the seed) `0xcbf29ce484222325`, prime `0x100000001b3`, wrapping
multiplication, no length prefix, no terminator, no case folding or Unicode normalisation, no
per-build or per-process seed. The result is the same on every target, endianness and build
profile, and in `const` items. A `LocKey` is stored as that `u64` (little-endian in the binary
codec, a number in RON and JSON), which is what saves already hold. Changing any part of this
changes every saved and cooked key, so it would take a key-format version and a migration, and
is a Person check. A collision is fixed by renaming one of the two ids, never by changing the
hash.

**The id grammar.** One or more segments joined by `.`; a segment is one or more of `a-z`,
`0-9`, `_` and `-`; at most 128 bytes. `LocKey::check_id` says which rule an id breaks. The
hash does not depend on it (any string hashes), so a game's table that breaks it still loads;
the scan reports such ids as problems so the engine's own stay clean.

**API.**

```rust
// euc_reflect
impl LocKey {
    pub const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    pub const PRIME: u64 = 0x0000_0100_0000_01b3;
    pub const MAX_ID_LEN: usize = 128;
    pub const fn from_id(id: &str) -> LocKey;              // unchanged
    pub fn check_id(id: &str) -> Result<(), LocIdError>;
}
impl fmt::Display for LocKey { /* loc:0123456789abcdef */ }
pub enum LocIdError { Empty, TooLong(usize), EmptySegment, BadChar(char) }
pub struct LocIdSite { pub id: String, pub origin: String }
pub struct LocKeyCollision { pub key: LocKey, pub first: LocIdSite, pub second: LocIdSite }
// Display: `loc key collision: "a" (origin) and "b" (origin) both hash to loc:...; rename one`

/// Every id seen, by key (a BTreeMap), with where each was first seen.
#[derive(Clone, Debug, Default)]
pub struct LocKeySet { /* .. */ }
impl LocKeySet {
    pub fn new() -> Self;
    pub fn insert(&mut self, id: &str, origin: &str) -> Result<LocKey, LocKeyCollision>;
    pub fn id_of(&self, key: LocKey) -> Option<&str>;
    pub fn iter(&self) -> impl Iterator<Item = (LocKey, &LocIdSite)>;   // key order
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
}

pub mod settings {
    pub fn setting_name_id(key: &str) -> String;                 // setting.<key>.name
    pub fn setting_help_id(key: &str) -> String;                 // setting.<key>.help
    pub fn setting_option_id(key: &str, value: &str) -> String;  // setting.<key>.<value>
    impl Setting { pub fn loc_ids(&self) -> Vec<String>; }       // name, help, options
}

// euc_knowledge::loc_ids
pub const IGNORE_MARKER: &str = "loc-ids: ignore";
#[derive(Clone, Debug, Default)]
pub struct LocIdScan { pub keys: LocKeySet, pub collisions: Vec<LocKeyCollision>,
    pub bad_ids: Vec<(LocIdSite, LocIdError)>, pub bad_tables: Vec<String>,
    pub dynamic_sites: Vec<String>, pub sites: usize, pub rust_files: usize,
    pub tables: usize, pub settings: usize }
impl LocIdScan {
    pub fn add(&mut self, id: &str, origin: &str);
    pub fn scan_rust(&mut self, root: &Path, base: &Path) -> io::Result<()>;
    pub fn scan_rust_text(&mut self, text: &str, path: &str);
    pub fn scan_tables(&mut self, root: &Path, base: &Path) -> io::Result<()>;
    pub fn scan_table_text(&mut self, text: &str, origin: &str);
    pub fn scan_catalogue(&mut self, catalogue: &Catalogue);
    pub fn is_ok(&self) -> bool;
    pub fn problems(&self) -> Vec<String>;
}
pub fn scan_engine(engine: &Path) -> io::Result<LocIdScan>;   // the engine's sources

// xtask
// cargo run -p xtask -- loc-keys [--list] [--rust <dir>]... [--strings <dir>]...
// check-deps runs the same check over the engine as "loc key check".
```

**What the scan reads.** (1) Rust sources under `crates/`: every string literal passed straight
to `LocKey::from_id(` or `TextSource::key(`; any other argument is counted as a dynamic site and
listed by `--list`, not hashed. Comment lines and lines marked `loc-ids: ignore` are skipped. (2) String tables: every `*.ron` file under a `strings/` folder,
read as a map from id to anything (the current `{"id": "text"}` form and a later richer entry
both parse); each key is an id. (3) The settings catalogue: for each setting with a player
row, its name, help and choice option ids, built by the same functions `euc_settings` uses.
Origins are `path:line` for sources, `path` for tables and `settings:<key>` for the catalogue.
The same id seen twice is fine; two different ids with one key are a collision, and so is a
bad id; either fails the check.

**Steps.**
1. `loc.rs`: the contract as the type's docs, the constants (and `from_id` written with them),
   `Display`, `check_id`, `LocKeySet` and `LocKeyCollision`; unit tests.
2. `tests/loc_key_goldens.rs`: the FNV reference vectors, the engine's own ids, a real
   colliding pair found offline, and `const` evaluation.
3. `settings.rs`: the three id builders; `euc_settings/src/menu.rs` uses them; `Page::title`
   from literal ids; a test that `source_strings` and the menu agree.
4. `euc_knowledge/src/loc_ids.rs`: the three scans and `scan_project`; tests on a temp tree,
   including a collision and a bad id.
5. `xtask loc-keys [--list] [--rust <dir>]... [--strings <dir>]...`, and the same check in
   `check-deps`.
6. Docs: spec Implementation status, the sketch's signature, `progress.md`.

**Tests.** `euc_reflect/src/loc.rs`: `the_hash_is_fnv1a_64_with_the_documented_constants`,
`ids_follow_the_grammar`, `a_set_reports_both_ids_of_a_collision`,
`the_same_id_twice_is_not_a_collision`. `euc_reflect/tests/loc_key_goldens.rs`:
`fnv_reference_vectors`, `engine_ids_keep_their_keys`, `a_key_is_stored_as_its_number`, `a_known_colliding_pair_is_caught`, `keys_are_const`. `euc_knowledge/src/loc_ids.rs`: `the_scan_finds_literal_ids_and_counts_dynamic_ones`,
`tables_are_read_as_maps_of_ids`, `a_collision_across_a_table_and_code_names_both`,
`bad_ids_are_reported_with_where_they_were_seen`, `catalogue_ids_match_the_menu_builders`,
`literals_are_read_only_when_whole`. `euc_settings`: `page_titles_match_source_strings`.
xtask: the check passes on the engine tree.

**Settings.** None. The check is a build step, not a setting.

**Done when.** `cargo test -p euc_reflect -p euc_knowledge -p euc_settings -p xtask`,
`cargo run -p xtask -- loc-keys`, `check-deps`, `check-plan`, `check-settings` and
`cargo run -p xtask -- ci` pass.

**Review.** The hash's bytes are unchanged (the goldens in this package match what `main`
computed before it). The contract in `loc.rs` names algorithm, seed, prime, width and input
bytes. A collision names both ids and where each came from. No `HashMap` in the scan; output
in key order.

**Built (review).** As above. `cargo run -p xtask -- loc-keys` on the engine: 384 ids from 409
sites (1,828 Rust files, no string tables, 120 player settings), no collision, no bad id, 26
dynamic sites. Provisional on: nothing; REFL-02 is `done`.

Choices and why:
- **The hash is the one already in use.** FNV-1a 64 is what `main` computed and what saves (the
  narrative journal, settings locks) already store, so writing it down changes no saved or
  cooked byte and needs no version bump or migration. The goldens were computed before any code
  changed. At 64 bits the chance of any collision among 100,000 ids is about 3 in 10^10, and the
  check catches the rest; a stronger or wider hash would buy nothing a rename does not, at the
  cost of a key-format change. No seed is mixed in: a per-build seed would make keys differ
  between builds, which is exactly what must not happen.
- **A real colliding pair in the goldens.** `c.8d3411ac41b40c8c` and `c.521763bcf76ced5a` both
  hash to `0x9c0894ac7e86d3f4`; found with a distinguished-point (parallel rho) search over ids
  of the form `c.<16 hex>`, about 25 s on four cores. Tests of the set, the scan and the error
  text use it, so the collision path is exercised with the real hash, not a test hook.
- **The check is `xtask loc-keys`, run inside `check-deps`, not `xtask schema`.** The spec's
  step 11 named `xtask schema`, which runs codegen; the key check needs no build and fits the
  source checks `check-deps` already runs in `ci` (content, bench guards), so no CI pipeline
  file changed. `xtask schema` is unchanged.
- **The scan lives in `euc_knowledge`** (a tool crate that already reads the settings catalogue),
  with the hash and `LocKeySet` in `euc_reflect`, so a game's own tools or cook can run the same
  check over its tables and code (`--rust`, `--strings`, or the library), in one key space with
  the engine's ids. No new crate edge.
- **What is an id in code.** Only a literal passed straight to `LocKey::from_id(` or
  `TextSource::key(`. Ids reached through a variable or `format!` are counted as dynamic sites,
  not guessed at. The settings menu's `format!` ids now come from one set of builders in
  `euc_reflect::settings` that the scan also uses, and `Page::title` names its seven ids
  literally, so the settings ids, the bulk of the engine's, are all checked.
- **An id grammar** (`a-z0-9_-` segments joined by `.`, at most 128 bytes) is checked for the
  engine's ids; the hash does not depend on it, so a game table that breaks it still loads.

Still open:
- Ids the code reaches through variables (26 sites today: the session browser's match arms, UI
  templates, a settings lock reason from an agent call) are checked only once a string table
  names them. The engine ships no string table yet; when it does (UI's cooked `.mloc`, ui-runtime
  item 17), the string-table processor should run `LocKeySet` over every table it cooks, so the
  cook stops on a collision too.
- The spec says a `LocKey` reflects as its id string in text formats; it is still a number in
  RON and JSON (it has no `Reflect` impl), which is what saves hold. Changing that needs a
  reverse table at save time and is not part of this package.
- A literal that starts on the line after `from_id(` counts as dynamic.
- The same id meaning two things is not a hash collision and is not caught: a choice option
  whose value is `name` or `help` would share `setting.<key>.name` with the row's name. No
  setting has one today; the settings check could refuse those values.

Person check:
- (Delegated, Decision Maker, 2026-12-08: met, the permanent key format approved, batch40-ruling-b Q2; migration and text form filed as REFL-20.) The hash contract in `euc_reflect/src/loc.rs` (FNV-1a 64, offset basis `0xcbf29ce484222325`,
  prime `0x100000001b3`, UTF-8 bytes as given, no seed): confirm it as the permanent key format.
  No saved or cooked bytes changed.
- (Delegated, Decision Maker, 2026-12-08: decided as built.) The id grammar, and that `check-deps` now fails on a bad engine id.
- (Delegated, Decision Maker, 2026-12-08: decided as built.) The scan in `euc_knowledge` (an ai-tooling crate) rather than a crate of its own or `xtask`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B2, #742 (`20fdeb0a`) read on main; REFL-20 filed; record `reviews/done-sweep/REFL-06.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### REFL-07 `#[script_api]` and function reflection

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REFL-02 | done |

**Goal.** Any crate can mark a free function, or the public methods of an inherent `impl` block,
as part of the script API without depending on `euc_script`, and a tool reads what was marked
from the type registry as an `FnInfo`: its stable path and id, each parameter's name, how it is
passed and its reflected type, the return type, the receiver, the doc comment, `stability` and
`since`, and Rust's own `#[deprecated]`. The registry lists functions in path order beside
types. Scripting's bindgen (SCRIPT-05) reads it; this crate generates no bindings. A function
that is never registered costs one `static` and nothing at run time.

**Read first.** Module spec: What to build items 2 and 18, the `FnInfo` sketch, "Type paths",
the interface row for scripting and the accepted request "`#[script_api]` and free functions",
Task slicing step 12 (its gate), Module rules 2 and 3. Scripting spec: What to build items 2
and 3 (bindgen's four outputs, stability levels `Stable`, `Experimental`, `Internal`), the
"Generated API" sketch (`pub use euc_reflect::script_api`), invariant 7. This spec: REFL-02 and
REFL-14 (`FieldInfo::type_info` as a function, `register_nested`). `euc_reflect/src/registry.rs`
(`TypeInfo`, `TypeRegistry`, `resolve_name`), `src/loc.rs` (the FNV-1a 64 contract),
`euc_reflect_macros/src/lib.rs` (`check_path`, `doc_text`, `parse_attr_list`, `replace_self`).

**Change.** `euc_reflect_macros`: new `src/script_api.rs` (the attribute and `fn_info!`), its
entry points in `src/lib.rs`, and syn's `full` feature (syn is already in the lock; no new
crate). `euc_reflect`: new `src/function.rs` (`FnInfo`, `ParamInfo`, `Pass`, `Receiver`,
`Stability`, `Deprecation`, `FnId`, `ScriptMethods`, `FnRegisterError`), the function half of
`TypeRegistry` in `src/registry.rs`, the exports in `src/lib.rs`, and `tests/script_api.rs`.
No other crate changes; no setting is added.

**API.**

```rust
// euc_reflect
pub use euc_reflect_macros::{fn_info, script_api};

#[non_exhaustive] pub struct FnInfo {
    pub name: &'static str,                 // the function's own name
    pub path_pin: Option<&'static str>,     // #[script_api(path = "...")]
    pub module: &'static str,               // module_path!() where it was written
    pub owner: Option<fn() -> &'static TypeInfo>, // the impl's type, for a method
    pub receiver: Receiver,                 // None, Ref, Mut, Value
    pub params: &'static [ParamInfo],
    pub ret: Option<ParamInfo>,             // None for `()`
    pub attrs: &'static [Attr],             // stability, since, then attr(...)s
    pub doc: &'static str,
    pub deprecated: Option<Deprecation>,
}
impl FnInfo {
    pub fn path(&self) -> String;           // the pin, else owner path or module, then ::name
    pub fn id(&self) -> FnId;               // FNV-1a 64 of path(), as LocKey
    pub fn stability(&self) -> Stability;
    pub fn since(&self) -> Option<&'static str>;
    pub fn attr(&self, key: &str) -> Option<Option<&'static str>>;
    pub fn signature(&self) -> String;      // canonical one-line text, for goldens and compat
}
#[non_exhaustive] pub struct ParamInfo { pub name, pub type_name, pub pass: Pass,
    pub type_info: fn() -> &'static TypeInfo }
pub enum Pass { Value, Ref, Mut }
pub enum Receiver { None, Ref, Mut, Value }
pub enum Stability { Stable, Experimental, Internal }
pub struct Deprecation { pub since: Option<&'static str>, pub note: Option<&'static str> }
pub struct FnId(pub u64);
pub trait ScriptMethods { const SCRIPT_METHODS: &'static [FnInfo]; }
pub enum FnRegisterError { DuplicatePath { path }, IdCollision { id, first, second } }

impl TypeRegistry {
    pub fn register_fn(&mut self, info: &'static FnInfo) -> Result<FnId, FnRegisterError>;
    pub fn register_methods<T: ScriptMethods>(&mut self) -> Result<(), FnRegisterError>;
    pub fn functions(&self) -> impl Iterator<Item = &'static FnInfo> + '_; // path order
    pub fn function(&self, path: &str) -> Option<&'static FnInfo>;
    pub fn function_by_id(&self, id: FnId) -> Option<&'static FnInfo>;
    pub fn resolve_function(&self, name: &str) -> Result<&'static FnInfo, NameError>;
    pub fn function_count(&self) -> usize;
}
```

**Steps.**
1. The attribute on a free function: `#[script_api(stability = "stable", since = "0.4")]`,
   with optional `path = "crate::module::name"` (the type path grammar; it must end in the
   function's name) and `attr(key)` / `attr(key = "value")` as `#[reflect]`'s. It keeps the
   function as written and adds a hidden `static __EUC_SCRIPT_FN_<name>: FnInfo` beside it with
   the function's visibility. `fn_info!(path::to::name)` names that static, so
   `registry.register_fn(fn_info!(apply))` needs no knowledge of the hidden name.
2. On an inherent `impl` block (not a trait impl): every `pub fn` in it is part of the API, with
   the block's `stability`, `since` and `attr`s, which a method's own `#[script_api(...)]`
   overrides key by key; `#[script_api(skip)]` leaves a public method out. The block gains an
   `impl ScriptMethods for T`, so one type has one annotated block; a second is the compiler's
   conflicting-impl error. A method's path is the owner type's reflected path (its pin when it
   has one) then `::name`, unless the method pins its own.
3. What a signature may hold, each refused at compile time with an error that names the
   function and the parameter: no generic parameters on the function or the block, no
   `async`, `unsafe`, `extern` or variadic functions, no `impl Trait`, no pattern parameters
   (an identifier, `mut` allowed), no reference return. A parameter is passed by value, `&T` or
   `&mut T`; `T` (with `Self` replaced by the block's type) must implement `Reflect`, which the
   compiler checks through `<T as Reflect>::type_info` and reports with Reflect's own "is not a
   reflected type" message. `&str` is recorded as `String` passed by `Ref`. A receiver is
   `self`, `&self` or `&mut self`; the owner type must implement `Reflect`. Returning `()` or
   nothing records no return; `Result` and other unreflected returns are refused for now.
4. `stability` is one of `stable`, `experimental` and `internal`, `experimental` when not given,
   so nothing is stable by accident; `stable` needs `since`. `since` is a version
   `MAJOR.MINOR` or `MAJOR.MINOR.PATCH`. Both are stored as `Attr`s (`stability` always,
   `since` when given) ahead of the `attr(...)`s, as the module spec says; reflection checks
   their spelling because it owns the attribute's grammar, and gives typed readers.
5. `#[deprecated]`, `#[deprecated = "note"]` and `#[deprecated(since, note)]` on the function
   are read into `deprecated`; the function keeps the attribute, so Rust callers still warn.
   The doc comment is stored as `FieldInfo::doc` is (lines trimmed, joined by spaces).
6. Ids. `FnInfo::path` is the one stable name, as a type path is (ECS-22): the pin, else the
   owner type's path or `module_path!()`, then `::` and the name. `FnId` is FNV-1a 64 of the
   path's UTF-8 bytes with `LocKey`'s constants, so it does not depend on compile order, link
   order or the toolchain. Moving a function changes its path unless it is pinned.
7. The registry keeps functions by path in a `BTreeMap` and ids in a second one. Registering
   the same `FnInfo` twice is one entry; a different function with a path already registered is
   `DuplicatePath`; two paths with one id is `IdCollision`, naming both. Registering a function
   also registers the struct, tuple struct and enum types its owner, parameters and return
   reach, as `register_nested` does, so bindgen finds every type it names in the same registry.
   `resolve_function` takes a path or a unique last segment (`resolve_name`'s rule).
8. `signature()` is canonical text built from the paths: `path(&self, name: &type_path, ...)
   -> type_path`, so a compat checker can compare two builds without Rust types.

**Tests.** `euc_reflect/tests/script_api.rs`, over generic fixture functions and types:
`an_annotated_function_is_listed_with_its_attrs` (the Task slicing gate),
`functions_list_in_path_order_whatever_the_registration_order`,
`registering_a_function_twice_keeps_one_entry`,
`two_functions_with_one_path_are_refused`, `a_pinned_path_names_the_function`,
`method_paths_follow_the_owner_types_path_and_pin`,
`parameters_record_name_pass_and_type`, `str_is_recorded_as_string_by_ref`,
`a_unit_return_records_none`, `an_impl_block_exposes_its_public_methods_only`,
`a_method_overrides_the_blocks_stability_and_skip_leaves_it_out`,
`deprecation_and_docs_are_read`, `ids_are_fnv1a_of_the_path_and_pinned_by_goldens`,
`registering_a_function_registers_the_types_it_names`,
`resolve_function_takes_a_path_or_a_unique_short_name`, `signatures_are_canonical`,
`the_function_still_runs_as_written`. Unit tests of the collision path in `registry.rs`
(two paths with one id need a made-up id) and of the parser in `script_api.rs`. Compile-fail
doctests on `script_api` in `lib.rs`: a generic function, an `async` function, a parameter type
that is not reflected, an unknown stability, `stable` without `since`, a pin that does not end in
the name, a trait impl, `#[script_api]` on a private method of an annotated block.

**Settings.** None. Nothing here runs on the tick or has a value a person tunes.

**Done when.** From `engine/`: `cargo test -p euc_reflect -p euc_reflect_macros`,
`cargo run -p xtask -- check-plan`, and `cargo run -p xtask -- ci`.

**Review.** Ids and order do not depend on compile, link or hasher order. Nothing runs before
`main` and nothing is registered unless asked (no inventory, no global constructor). Every
refusal names the function and the parameter. The registry's existing type behaviour and every
existing test are unchanged. No serde type in a public signature (Module rule 4).

**Built (review).** As above: `#[script_api]` and `fn_info!` in `euc_reflect_macros`
(`src/script_api.rs`), re-exported by `euc_reflect`; `FnInfo`, `ParamInfo`, `Pass`, `Receiver`,
`Stability`, `Deprecation`, `FnId`, `ScriptMethods`, `FnRegisterError` and `signature_type` in
`euc_reflect/src/function.rs`; the function half of `TypeRegistry`. Tests: the seventeen in
`tests/script_api.rs` named under Tests, `two_paths_with_one_id_are_refused_naming_both` and the
`function.rs` unit tests, the parser's unit tests (every refusal's message names the function and
the parameter), and ten doctests on `script_api` (one example, nine `compile_fail`: generic,
`async`, unreflected parameter, unknown stability, `stable` without `since`, a pin that does not
end in the name, a trait impl, a private marked method, two annotated blocks for one type), each
checked by hand to fail for its own reason. Provisional on: nothing; REFL-02 is `done`.

Choices and why:
- **Explicit registration, no global collection.** Types are registered by hand
  (`register::<T>()`), so functions are too (`register_fn(fn_info!(f))`,
  `register_methods::<T>()`). No `inventory` or `linkme` (a new crate, and code run before
  `main`), nothing listed that a build does not ask for, and a function never registered costs
  one `static`. A per-crate list of everything marked, if a game wants one, can be added later
  without changing `FnInfo`.
- **A hidden `static` and `fn_info!` for free functions; a trait for blocks.** A function's name
  is in the value namespace, so the `FnInfo` cannot share it; `fn_info!` hides the generated
  name. A block gets `impl ScriptMethods`, so `Self` resolves in the constant and one type has
  one annotated block (a second is the compiler's conflicting-impl error, not a silent merge).
- **`pub` only, and every `pub fn` in a marked block.** The script API is public and stable;
  a block that is marked exposes what it makes public, and `skip` is the explicit way out.
  A private method marked by itself is an error rather than silently left out.
- **Paths, not compile order, make ids.** `FnId` is FNV-1a 64 of the path with `LocKey`'s
  constants (one hash contract in the crate). A method's path follows its owner type's
  reflected path, so pinning a type pins its methods; `path = "..."` pins one function.
  The path of a method is built at run time from the owner's `TypeInfo`, so `FnInfo::path`
  returns a `String`, and the registry keys by it.
- **Types as functions, as `FieldInfo::type_info`.** `ParamInfo::type_info` is
  `<T as Reflect>::type_info`, so a constant can hold it and a type that is not reflected is
  `Reflect`'s own "is not a reflected type" error at the parameter. The module spec's sketch
  (`&'static TypeInfo` pairs) is the same information.
- **`stability` and `since` as `Attr`s**, as item 18 says, with typed readers
  (`FnInfo::stability`, `since`). Reflection checks their spelling because it owns the
  attribute's grammar; `experimental` is the default so nothing is stable by accident, and
  `stable` needs `since` (scripting invariant 7 compares stable items by version).
- **Strict signatures for now.** By value, `&T` or `&mut T` of a reflected `T`; `&str` as
  `String`. Generic, `async`, `unsafe`, `extern`, `impl Trait`, slice, reference and `Result`
  returns are refused with the WP that would lift each, so the first bindings are ones every
  back end (WIT, graph nodes, host shims) can express. Widening later breaks nothing.
- **Registering a function registers its types**, structs and enums only (as
  `register_nested`), so bindgen finds every type a signature names in one registry.
- **`signature()` from type paths**, containers as `Vec<T>` / `Option<T>`, a fixed array as
  `array<T>` (its length is not in its `TypeInfo`): canonical text for goldens and SCRIPT-05's
  compat check.
- **No call thunk.** The scripting spec has bindgen generate the host shims (item 2, (c)), so
  this crate records and does not call. A type-erased call through `Value`, which the graph
  interpreter and agent tools would use, is REFL-17.

Still open:
- No engine crate marks a function yet; the first adopters come with SCRIPT-05's bindgen.
- Calls through `Value`, fallible (`Result`) returns and host context parameters such as a
  `&mut World` the host supplies: REFL-17. Async functions and callbacks waited for the WASM
  sandbox to say how a script awaits: it calls guests synchronously, so an async function cannot be
  linked, and a script waits through SCRIPT-34's events (`reviews/script07-ruling.md`); overloading needs nothing,
  since Rust has none and paths differ.
- `#[script_api]` on types, resources and events: REFL-16. Functions in the schema export and
  the agent catalogue: REFL-18.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P1. The public API this adds to `euc_reflect` (`FnInfo` and its builders,
  `TypeRegistry::register_fn`, `register_methods`, `functions`, `function`, `function_by_id`,
  `resolve_function`, `function_count`), and the id contract: `FnId` is FNV-1a 64 of
  `FnInfo::path` with `LocKey`'s constants, pinned by a golden in `tests/script_api.rs`.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P2. `euc_reflect_macros` turns on syn's `full` feature (syn is already in the lock
  with it through other crates; `Cargo.lock` did not change).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #794 against its Review line (no B or S); person checks met (P1, P2); record `reviews/done-sweep/REFL-07.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REFL-08 Schema packages for mods

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | REFL-05 | todo |

**Scope.** Schema packages with stable `$id`s outside the engine binary for WASM mods; compile-fail
tests for field-id reuse; optional generated codecs for replication.

**Spec.** [Evolution path](../../modules/core/reflection.md#evolution-path) v3.

### REFL-09 Settings files reader in reflection

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** Move the settings files reader and writer (`load_catalogue`, `LoadedCatalogue`,
`load_values`, `save_value`, `config_dir`, `games`, `MODULES_DIR`, `SETTINGS_SUFFIX`, `GAMES_DIR`,
`PROJECT_CONFIG_DIR`) from `euc_knowledge::settings` into `euc_reflect::settings::files`, behind a
new non-default `project-files` feature. `euc_knowledge` re-exports them under their old paths and
keeps `check_project` and `settings_path`, which need the module specs. Module surfaces below
layer 6 that read settings (MAT-14, SET-10, NAV-13) then move without `euc_knowledge`. Behaviour
does not change, and a saved value's file header stays byte-identical. Chosen by a design review
on 2026-10-24 over host injection and splitting the surfaces.

**Tests.** `reads_the_catalogue_and_reports_strays`, `saves_and_removes_values_per_module` (in
`euc_reflect`, over a small project in a temp folder); `the_engine_settings_catalogue_is_sound`
stays in `euc_knowledge`.

**Spec.** [Reflection](../../modules/core/reflection.md), Interface requests;
[settings](../../settings.md).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A5; record `reviews/done-sweep/REFL-09.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REFL-10 Session values

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | REFL-09 | done |

**Goal.** `SessionValues`: a map of `Session` setting values checked against the catalogue (the key
exists, its scope is `Session`, the value fits its kind), layered last over a game's resolved values.
A `Session` setting with `restart` is fixed when the session opens; changing it later is refused.
The catalogue check drops its blanket refusal of live `Session` settings and applies the usual rule
(a live setting needs a crate that reads it); a value file holding a `Session` key stays an error.
settings.md §3 and §6 take the text in reviews/p3b-crates-tran04-decision.md.

**Tests.** Session values override resolved values; a key of another scope, an unknown key and a
bad value are refused; a `restart` setting refuses a change after open; a live `Session` setting no
crate reads is reported, and one a crate reads passes.

**Done when.** `cargo test -p euc_reflect`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No `Session` value is ever written to a file; `settings_set` still refuses `Session` keys.

**Built (review).**
- `euc_reflect::settings::SessionValues` holds a session's values for `Session` settings:
  - `set(catalogue, key, value)` checks that the key exists, that it is a `Session` setting, that
    it is live (as `settings_set` requires), and that the value fits its kind and is offered.
  - `from_values` checks a whole map before open and returns every problem.
  - `open()` fixes the `restart` settings; a later change to one is refused, and setting the same
    value again is not a change.
  - `apply(&mut Resolved)` layers the values last, with a new `Source::Session`.
  - Nothing writes a file. `settings_set` and `config_dir(Session)` are unchanged, so a
    `Session` key is still refused there.
- The catalogue check's blanket refusal of live `Session` settings is gone. A live one now
  falls under the usual rule in `euc_knowledge::settings::check_project`: some source file of
  the module's crates must name it. A value file holding a `Session` key stays an error, as a
  key of another scope.
- `settings.md` §3, §6 and §7 take the ruling's text, and §6 names `SessionValues`.
- Tests:
  - `euc_reflect`: session values override resolved values; another scope, an unknown key, a bad
    value and a setting not built yet are refused; a `restart` setting is fixed at open; a
    catalogue with live `Session` settings has no problems; a value file with a `Session` key is
    reported.
  - `euc_knowledge`: a one-module project in a temporary folder, with a live `Session` setting
    its crate names (no problem) and one it does not ("no source file").
- No `Session` row turns live here: each module does that in its own next WP, after MCP-22.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B3 (sample, passed); record `reviews/done-sweep/REFL-10.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### REFL-11 Object-safe `Reflect`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | done |

**Goal.** `Reflect` is object safe, as the module spec's item 1 and API sketch say, so tools can
hold a `&dyn Reflect` of a live value. Construction moves to `FromReflect`.

```rust
pub trait Reflect: Any + Send + Sync {
    fn type_name(&self) -> &'static str;
    fn reflect_type(&self) -> &'static TypeInfo;
    fn to_value(&self) -> Value;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn type_info() -> &'static TypeInfo where Self: Sized { &OPAQUE_INFO }
}
pub trait FromReflect: Reflect + Sized {
    fn from_value(value: &Value) -> Result<Self, ReflectError>;
}
```

`derive(Reflect)` emits both; every hand-written impl moves `from_value` to `FromReflect`. If a
non-`Send` or non-`Sync` impl exists, the implementer reports it and does not drop the bounds.

**Tests.** A `&dyn Reflect` of a derived struct, an enum and a primitive reports its `TypeInfo`
and `Value`, and downcasts. Every existing test, unchanged in meaning.

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros`; `cargo build --workspace`;
`cargo run -p xtask -- ci`.

**Review.** A person reviews: this changes the public `Reflect` trait (module spec, Human review
required). `Value` stays off the tick (REFL-D4).

**Built (review).** `Reflect` is object safe: `&dyn Reflect` and `Box<dyn Reflect>` hold a live
value of any reflected type, report its `TypeInfo` (`reflect_type`), name (`type_name`) and
`Value` (`to_value`), and downcast back (`is`, `downcast_ref`, `downcast_mut` on `dyn Reflect`,
or `as_any`/`as_any_mut`). `from_value` moved to `FromReflect: Reflect + Sized`, which
`derive(Reflect)`, the deprecated `derive_reflect!`, the primitives, `String`, `Vec<T>`, `[T; N]`,
`Option<T>` and every hand-written impl in the workspace now implement. Provisional on: nothing;
REFL-02 is `done`.

Choices and why:
- **Saved bytes do not change.** No `to_value` or `from_value` body changed; each `from_value`
  moved, unedited, into a `FromReflect` impl beside its `Reflect` impl. The existing goldens
  (REFL-14's `versioned_goldens`, REFL-06's `loc_key_goldens`, the cell-delta, voxel, procgen
  graph and world-cook tests) pass unchanged, and `object_safe.rs` checks that the bytes of a
  value read through `&dyn Reflect` are the bytes of the concrete value.
- **`reflect_type`, `as_any`, `as_any_mut` live on a supertrait, `ReflectAny`, with one blanket
  impl for every `T: Reflect`,** where the sketch above puts them on `Reflect` itself. Behind a
  `dyn Reflect` or a `T: Reflect` bound they are called the same way. The blanket impl means no
  hand-written impl has to repeat three lines of boilerplate, and none can get them wrong:
  `reflect_type` is always `T::type_info()`, and `ReflectAny` cannot be implemented by hand
  (it would overlap the blanket impl). `ReflectAny` also gives `as_reflect`/`as_reflect_mut`, so
  generic code turns a `T` into a `&dyn Reflect` without naming it. A `Debug` impl for
  `dyn Reflect` prints the type name and its `Value`.
- **`Send + Sync + 'static` are bounds of `Reflect`.** Every type that implemented `Reflect` in
  the workspace already met them; no impl had to change and none was dropped.
- **Generic code that builds values bounds on `FromReflect`.** `World::register_reflect`,
  `ComponentType::reflect` (ECS) and `args_from_json` (agent surface) now take
  `T: FromReflect`; everything else that only reads a value keeps `T: Reflect`. A derived
  generic type gets `T: Reflect` on its `Reflect` impl and `T: FromReflect` on its
  `FromReflect` impl.
- **Mechanical changes in other crates** (no behaviour change): the hand-written impls in
  `euc_ecs` (`Entity`, `EntityGuid`), `euc_asset_db` (`AssetId`), `euc_replication`
  (`ConditionId`), `euc_world` (`CellDelta`), `euc_procgen` (`ProcGraph`) and `euc_lighting`
  each split `from_value` into a `FromReflect` impl; call sites of `T::from_value` import
  `FromReflect` or bound on it.

Still open:
- The module spec's sketch also lists `get_field`, `set_field`, `as_value` and `apply_patch` on
  `Reflect`; they are not built (field access goes through `Value` and `Patch`). Adding any of
  them now is a default method on an object-safe trait, so it no longer needs a trait break.
- REPL-22's `SinkValue::reflect(&self) -> &dyn Reflect` can now be written; it is replication's
  change and is not made here.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P3. The public `Reflect` trait changed (module spec, Human review required): the
  `ReflectAny` supertrait in place of methods on `Reflect`, and `FromReflect` as the construction
  trait.

> **From REPL-22.** Replication's `SinkValue` gains `reflect(&self) -> &dyn Reflect` once this
> lands, without changing `ReplicationSink`.

> **From REPL-08.** Reflection has no `u64` (`Value::U64` is in the spec, not built);
> `OwnerChange { at_tick: u64 }` is therefore not `Reflect` and is registered by name. It becomes
> `Reflect` when `u64` lands.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #767 (no B or S); the `Reflect` trait change approved (P3); record `reviews/done-sweep/REFL-11.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REFL-12 `derive(Reflect)` refuses duplicate reflected names

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | REFL-02 | done |

**Goal.** Two fields, or two variants, with the same reflected name after `rename` are a spanned
compile error naming both. Today nothing refuses them (`euc_reflect_macros/src/lib.rs`:413, :518):
`#[reflect(rename = "b")] a` beside a field `b` writes two `"b"` entries, and `from_value` reads the
first for both, so a round trip silently swaps a value. Off the P3b → P4 gate. Filed by the REFL-02
done ruling (`reviews/done-sweep/batch4-ruling-a.md` A2).

**Tests.** A `compile_fail` doctest for a duplicate field name and one for a duplicate variant name.

**Spec.** [reflection.md](../../modules/core/reflection.md) (derive).

**Built.** `#[derive(Reflect)]` refuses two reflected fields of one struct, or two variants of one enum, that reflect under the same name (by `rename` or by their own name), naming both: "field `a` reflects as `b`, the same name as field `b`; rename one". Skipped fields do not count. Tests: two `compile_fail` doctests on `euc_reflect` (a rename onto a sibling field, a rename onto a sibling variant).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row REFL-12; record `reviews/done-sweep/REFL-12.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### REFL-13 Bounded pre-allocation in `from_binary`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Goal.** Cap the up-front capacity `read_value` reserves for a list or struct (for example at 1,024
elements, and the rest grows) so peak allocation is a small multiple of the input. Today it reserves
`Vec::with_capacity(min(len, bytes left))` for every list and struct (`euc_reflect/src/lib.rs`:916,
:950, :961) before it reads any element, and keeps each ancestor's reservation while it descends:
nested structs that each declare `u32::MAX` fields reserve about (bytes left) × 72 bytes at each of
up to 65 levels, so a damaged 1 MiB save asks for about 4.7 GB before failing, and the global
allocator aborts on a refused request. REFL-05's "cannot over-allocate on any bytes" rests on this
code, which is REFL-01's. Off the P3b → P4 gate. Filed by the REFL-05 done-sweep ruling
(`reviews/done-sweep/batch5-ruling-a.md` A2).

**Tests.** Nested structs declaring `u32::MAX` fields stay under a counting-allocator bound.

**Spec.** [reflection.md](../../modules/core/reflection.md) (binary format).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_reflect --test binary_alloc`; `cargo run -p xtask -- ci`.

**Built (review).** `from_binary` reserves at most 1,024 items (`MAX_RESERVED_ITEMS`) for a list or struct before reading them; the rest grow as they are read. `tests/binary_alloc.rs` (its own binary, with `euc_memory::CountingAllocator` as the global allocator, a dev-dependency) decodes 60 nested structs that each declare `u32::MAX` fields over 1 MiB of padding: the largest single reservation stays under 1/60 of 8 × the input, and everything is freed. With the cap removed the test fails on a 75 MB reservation (about 4.5 GB over the 60 levels).
Since 2026-12-29 it runs without libtest's harness: libtest's main thread sometimes allocated inside the count, and the check that everything is freed failed by 96 bytes in a merge check (5 of 720 runs under load; none of 3,000 since).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A8 (built in 96af1d93), with the Done when line added; record `reviews/done-sweep/REFL-13.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### REFL-14 The versioned walk reaches containers and enum payloads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-05 | done |

**Goal.** `encode_versioned` and `decode_versioned` reach every versioned value in a tree, not
only those in the fields of structs and tuple structs. Today both walks skip a value inside
`Option<T>`, `Vec<T>`, an array or an enum variant, and only the holder's own migration covers a
change to it: this is the one path left where old data can load without its chain, and no other
work package owns it (ECS-21 only records that a container's `TypeInfo` is a leaf). It must land
before any save or scene format beyond WPART-13's leaf `CellDelta` adopts `encode_versioned`. Off
the P3b → P4 gate. Filed by the REFL-05 fix review (`reviews/refl05-pr523-review.md` F11; that
review, its F2 and F7, and the recheck on judging drops per value are not in this repository, so
this package is written from the outline, the module spec and the code).

**Read first.** Module spec [reflection.md](../../modules/core/reflection.md): Versioning,
Invariants, Implementation status. REFL-05 above, its Steps and its Built paragraph (the two
limits of `writes`, the check after the walk, "nested types are found through the fields of
structs and tuple structs only"). `euc_reflect/src/migrate.rs` (the whole file),
`registry.rs` (`TypeInfo`, `FieldInfo`, `TypeRegistry`), `lib.rs` (`Reflect` for `Vec<T>`,
`[T; N]`, `Option<T>`, `to_binary`, `MAX_DEPTH`), `euc_reflect_macros/src/lib.rs` (how a field
records its type, how an enum's payload is laid out). The one adopter:
`euc_world/src/activate/persist.rs` (`CellDelta::encode`, `decode_with`, the canonical-bytes
check), WPART-13, and the save file that carries its bytes, `euc_gameplay/src/save.rs` and
`save_world.rs` (GAME-43, GAME-45).

**Change.** `euc_reflect`: `src/registry.rs` (a container's element type, `register_nested`),
`src/lib.rs` (the element type of `Vec<T>`, `[T; N]` and `Option<T>`), `src/migrate.rs` (both
walks, header format 2, per-field `writes`, the check after the walk), new
`tests/migrations_containers.rs` and `tests/versioned_goldens.rs`. Golden tests of bytes
written by `main` before this change: `euc_world/tests/persistence.rs` (a cell delta) and
`euc_gameplay/tests/save_cells.rs` (a save file with cells). No other crate's code changes.

**API.**

```rust
impl TypeInfo {
    /// The element type of a list or an option: `T` of `Vec<T>`, `[T; N]`, `Option<T>`.
    pub const fn with_element(self, element: fn() -> &'static TypeInfo) -> Self;
    pub fn element_type(&self) -> Option<&'static TypeInfo>;
}
impl TypeRegistry {
    /// `T` and every struct, tuple struct and enum reachable from it through fields, variant
    /// fields and container elements.
    pub fn register_nested<T: Reflect>(&mut self);
}
impl Migration {
    /// The fields of the holder this step wrote whole (created or replaced in place), each
    /// with the versions of the types inside it.
    pub const fn writes_fields(self, fields: &'static [(&'static str, &'static [(&'static str, u16)])]) -> Self;
}
pub const VERSIONED_FORMAT: u8 = 2;   // reads 1 and 2
```

**Steps.**
1. **A container names its element.** `TypeInfo` gains a private-by-convention
   `element: Option<fn() -> &'static TypeInfo>` (a function, as `FieldInfo::type_info`, so a
   type that holds itself through a container still has a constant description), built per
   element type with an inline `const` so `Vec<A>` and `Vec<B>` get different descriptions.
   `Debug` leaves it out (a function prints as an address); `PartialEq` compares the element's
   path. A container described by hand without an element stays a leaf.
2. **Both walks enter every place a value can hold another.** A slot's type is walked by kind:
   a struct, tuple struct or enum is a node (registered, listed, migrated); a list or option
   enters its element (`Vec`, arrays, `Some`'s payload); an enum node's payload (a struct named
   after the variant) is walked field by field against that variant's `FieldInfo`s; primitives,
   opaque types and maps hold nothing the walk can see. `Value` shapes that do not match the
   type are left for `from_value` to refuse, as today.
3. **Header format 2.** Each entry of the type table is `(path, version, count u32)`: `count`
   is how many values of that type the body holds, found by the same walk at write time over
   the current layout. The table lists every versioned type reachable from the root by type
   (so the list does not depend on which containers are empty); `count` may be 0. Format 1
   files (every file written before this package) still load, with the rules they had: no
   counts, and an unlisted type is read as current.
4. **Which version a nested value is read at.** As REFL-05 for a field the walk meets, with
   two changes. A field the holder's chain named in `writes_fields` is read at the versions
   that entry gives, for the field and everything under it, whether the field is new or
   replaced in place (closes REFL-05's first limit). In a format 2 file a value whose type the
   file does not list was created by a step; one whose type is above version 1 and that no
   `writes` or `writes_fields` covers fails the load, because nothing says which layout it is
   in (closes the second limit). A type at version 1 has only one layout and needs no entry.
5. **Drops are judged per value** (format 2). After the walk, for each type the file lists
   below this build's version: the values met that the file held (read at the file's version)
   are counted, and if they are fewer than the file's `count`, the shortfall is excused only
   by a step that ran and names the type in `drops`. A value met elsewhere no longer stands in
   for one that vanished, and a type with no values in the file needs no `drops`. Format 1
   keeps the per-type rule.
6. **`register_nested::<T>()`** registers `T` and every struct, tuple struct and enum reached
   from it through derived fields, variant fields and container elements, once each, without
   recursion limits on self-holding types. Hand-written fields without a type are not followed.
7. **`MigrationSet::check`** also reports a `writes` or `writes_fields` entry naming an
   unregistered type, version 0, or a version above the type's.
8. **Goldens.** Bytes written by `main` at d636759 before this change, checked in as hex: a
   cell delta with something of everything, a whole save file with two cells' deltas, and
   format 1 values of reflection's own fixtures. Each still decodes to the same value.

**Tests.** `euc_reflect/tests/migrations_containers.rs`:
`a_container_names_its_element_type`,
`an_old_value_in_an_option_loads_migrated_and_is_listed_when_written`,
`an_old_value_in_a_vec_loads_migrated_and_is_listed_when_written`,
`an_old_value_in_an_array_loads_migrated_and_is_listed_when_written`,
`an_old_value_in_an_enum_variant_loads_migrated_and_is_listed_when_written`,
`an_enum_held_in_a_container_migrates_and_walks_its_payload`,
`a_value_nested_in_containers_of_containers_is_reached`,
`an_unregistered_element_type_is_an_error_both_ways`,
`a_self_holding_type_is_listed_once_and_walked_to_its_depth`,
`a_step_that_replaces_a_value_in_place_names_its_field_and_is_read_at_that_version`,
`a_field_a_step_wrote_is_read_at_the_versions_it_names_inside_containers`,
`a_created_value_above_version_1_that_no_step_names_is_refused`,
`a_created_value_at_version_1_needs_no_name`,
`a_value_moved_into_a_container_is_read_at_the_files_version`,
`a_vanished_value_is_refused_even_when_another_of_its_type_was_met`,
`a_declared_drop_excuses_the_shortfall`,
`a_type_with_no_values_in_the_file_needs_no_drop`,
`the_check_reports_bad_writes`,
`register_nested_registers_a_three_level_type`,
`the_same_value_gives_the_same_bytes`,
`damaged_format_2_bytes_never_panic` (every truncation and 20,000 seeded mutations).
`euc_reflect/tests/versioned_goldens.rs`: `format_1_bytes_of_current_values_load_the_same`,
`format_1_bytes_of_old_values_load_with_every_lock_migrated`.
`euc_world/tests/persistence.rs`: `a_delta_written_before_refl14_reads_the_same`.
`euc_gameplay/tests/save_cells.rs`: `a_save_written_before_refl14_loads_the_same`. Every
existing test in `migrations.rs` and `migrations_nested.rs` passes; their hand-built old files
are now written in header format 1, as the builds they stand for wrote them, and the tests that
compare what `encode_versioned` writes compare it with format 2.

**Settings.** None.

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros -p euc_world`,
`cargo test -p euc_gameplay --features world --test save_cells` and
`cargo run -p xtask -- ci` pass.

**Review.** No path loads old data without its chain: every place a registered versioned type
can sit in a derived type is walked, or the load fails. Old bytes (format 1) decode to what
they did before, except where the old reader loaded a value without migrating it or refused a
listed type the walk could not reach. `decode_versioned` cannot panic or over-allocate on any
bytes. Same value, same bytes. `TypeInfo`'s `Debug` output does not change.

**Built (review).** As above. Provisional on: nothing; REFL-05 is `done`. The review findings
the outline cites (`reviews/refl05-pr523-review.md` F2, F7, F11 and the recheck on judging
drops per value) are not in this repository, so what they asked for could not be checked
against them: F2 is read as `register_nested`, F7 as per-field `writes`, F11 as the walks, and
the recheck as the per-type counts below. If the recheck meant something else, step 5 is the
part to revisit. Choices made here:
- **A header format, not a save schema.** Judging drops per value needs to know how many
  values of a type the file held, which only the writer knows, so the table gains a `count`
  per type (format 2, 4 bytes an entry). Format 1 still loads with REFL-05's rules, so every
  cell delta and save written before this loads (the goldens), and nothing needs a migration
  of its own. `SAVE_SCHEMA` stays 4: the save holds a delta's bytes as they are. A build from
  before this refuses a format 2 delta as an unknown header format, as any older build
  refuses newer data.
- **Format 1 files reach containers too.** An old file lists each type once, at the one
  version its build wrote, so a value of a listed type in a list, option or variant is now
  migrated from that version. Before, it loaded unmigrated (when another value of its type
  sat in a field) or the load was refused; that is the only way an old file decodes
  differently, and the reflection golden shows it. An unlisted type in a format 1 file is read
  as current, as before.
- **Format 2 is stricter where the table is now complete.** It lists every type reachable
  from the root by type, so a value of an unlisted type was made by a step; above version 1
  and unnamed, it fails the load rather than being guessed current. A type with one version
  needs no name.
- **A field replaced in place is named in `writes_fields` and its old type in `drops`.** The
  replacement removed the value the file held there; the count check holds the step to saying
  so. A field a step only moves is named nowhere and is read at the file's version.
- **A copy is allowed:** more values met than the file held passes, since a step may
  duplicate a value. A copy can therefore hide another value of the same type that vanished
  without a `drops` (Still open).
- **Element types per instantiation.** `Vec<T>`, `[T; N]` and `Option<T>` build their
  `TypeInfo` in an inline `const`, so each `T` has its own; a `static` in a generic function
  would be shared by every `T`. `TypeInfo`'s `Debug` adds `element_path` for a container only,
  and `PartialEq` compares elements by path, so no other `TypeInfo`'s output changes.
  `component_layout_hash` (euc_world) does not read the element, so cooked layout hashes do not
  change.
- **`CellDelta`'s one-encoding check** compares bytes only when their header matches today's
  (format 2). A format 1 delta is read and not compared, since re-encoding it gives format 2;
  `euc_world`'s code is not changed.
- **Limits.** The value walks allow 256 levels, more than any value `from_binary` returns. Maps
  are not walked (there is no map impl). `register_nested` follows derived fields and
  container elements; a hand-written field without `with_type_info` is not followed.

Still open:
- (Delegated, Decision Maker, 2026-12-08: approved, batch40-ruling-b B3.) Person check: header format 2 (a `count` per listed type). Every cell delta written from now
  on has it; deltas and saves written before load as they did (goldens in `euc_world` and
  `euc_gameplay`), and a build from before this refuses the new bytes.
- (Delegated, Decision Maker, 2026-12-08: approved, batch40-ruling-b B3.) Person check: the stricter rules for format 2 files: a value a step created above version 1
  that no `writes` or `writes_fields` names fails the load, and a field replaced in place needs
  `drops` for the value it replaced.
- A step that copies a value can hide, in the count, another value of the same type that a
  step removed without `drops`. Telling them apart needs the old layout (MERF's field ids).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B3, #738 (`ef3427d4`) read on main; record `reviews/done-sweep/REFL-14.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### REFL-15 Field access and patches through `&dyn Reflect`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-11 | done |

**Goal.** A tool that holds a `&dyn Reflect` or `&mut dyn Reflect` of a live value reads one field
by path, writes one field by path, takes the whole value as a counted `Value` (`as_value`), and
applies a `Patch` in place (`apply_patch`), as the module spec's item 1 and API sketch list. REFL-11
made `Reflect` object safe and left these four out: today a tool copies the whole value out with
`to_value`, edits the `Value`, and rebuilds the value with `FromReflect::from_value`, which needs
the concrete type and resets every `#[reflect(skip)]` field to its default. A bad path or a value
of the wrong type is an error that names the path, never a panic, and a failed write changes
nothing.

**Read first.** Module spec: What to build items 1, 10 and 12, "Patch and undo", "What is
deliberately slow", the `Reflect` sketch, the settings row `reflect.trace_value_encodes`, the
budget row for `as_value`, invariant 5 and the agent surface's note that `ecs.set` calls
`apply_patch`. This spec: the Built paragraphs of REFL-05, REFL-06, REFL-11 and REFL-14.
`euc_reflect/src/lib.rs` (`Reflect`, `ReflectAny`, `FromReflect`, the container impls,
`ReflectError`), `src/patch.rs` (`Path`, `Patch::apply`), `euc_reflect_macros/src/lib.rs`
(`expand`, `from_fields`). For the Still open note only: `euc_world/src/activate/persist.rs`
(`apply_patch`, which reads a component's `Value`, patches it and sets it back) and
`euc_agent_surface/src/reflect.rs` (`args_from_json`).

**Change.** `euc_reflect`: `src/field.rs` (new: the path walk, `set_field`, `apply_patch`, the
`as_value` counter), `src/lib.rs` (trait methods, container impls, `ReflectError::Field`),
`src/patch.rs` (a list index step also names a tuple struct's field), `tests/field_access.rs`
(new). `euc_reflect_macros`: the derive emits the field hooks and `set_value`. No other crate
changes except where a bound change needs a mechanical edit to compile.

**API.**

```rust
pub trait Reflect: ReflectAny + Send + Sync {
    // as before: type_name, to_value, type_info

    // Hooks a type implements (the derive and the container impls do; a hand-written impl
    // may). The defaults say the type has no fields, no elements and cannot be written.
    fn reflect_field(&self, name: &str) -> Option<&dyn Reflect> { None }
    fn reflect_field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> { None }
    fn reflect_element(&self, index: usize) -> Option<&dyn Reflect> { None }
    fn reflect_element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> { None }
    fn set_value(&mut self, value: &Value) -> Result<(), ReflectError>;   // default: NotWritable

    // Built on the hooks; not meant to be overridden.
    fn as_value(&self) -> Value;                                        // to_value, counted
    fn get_field(&self, path: &Path) -> Result<&dyn Reflect, ReflectError>;
    fn get_field_mut(&mut self, path: &Path) -> Result<&mut dyn Reflect, ReflectError>;
    fn set_field(&mut self, path: &Path, value: &Value) -> Result<(), ReflectError>;
    fn apply_patch(&mut self, patch: &Patch) -> Result<(), ReflectError>;
}

pub fn value_encodes() -> u64;          // as_value calls so far, for the frame gate

#[non_exhaustive]
pub enum FieldError {
    NoField { path: String, at: String, type_name: &'static str, name: String },
    NoElement { path: String, at: String, type_name: &'static str, index: u32 },
    Mismatch { path: String, type_name: &'static str, message: String },
    NotWritable { path: String, type_name: &'static str },
}
// ReflectError gains
Field(FieldError),
```

**Steps.**
1. The hooks. A path step `Field(name)` reads `reflect_field`; `Index(i)` reads
   `reflect_element`, then a field named `i` (a tuple struct's or tuple variant's field). A
   derived struct answers its reflected fields by reflected name (skipped fields are not
   there); a derived enum answers the fields of the variant it holds, as a `Patch` path passes
   through an enum to its payload. `Vec<T>` and `[T; N]` answer their elements; `Option<T>`
   passes both hooks to its `Some` value, as `Patch` does.
2. `set_value` writes a whole `Value` over the value in place. It builds the new value first
   (`FromReflect::from_value`), so a value that does not fit is refused before anything is
   written. Then a derived struct writes each reflected field in place through the field's own
   `set_value`, falling back to moving the built field in, so skipped fields at every depth keep
   their values; an enum does the same when the variant is unchanged, and takes the built value
   when it changes; a list writes the common elements in place, then drops or appends the rest.
   Building needs `FromReflect` where `set_value` lives, so `Reflect` for `Vec<T>`, `[T; N]`,
   `Option<T>` and derived generic types bounds `T: FromReflect`.
3. `get_field`, `get_field_mut` walk the path with the hooks and report the first step that does
   not exist, with the walked prefix and the type there. `set_field` walks to the target and calls
   its `set_value`; a refused value is `FieldError::Mismatch` with the path, and a target that
   cannot be written (a hand-written impl without `set_value`) is written through its nearest
   writable ancestor: the ancestor's `Value` with the target replaced, then the ancestor's
   `set_value`.
4. `apply_patch` finds the longest path every op of the patch starts with, takes that node's
   `Value`, rebases the ops onto it, applies them with `Patch::apply` and writes the result with
   `set_value` (through an ancestor as in step 3). One slider drag rebuilds one field, not the
   component. All or nothing: `Patch::apply` changes a copy, and `set_value` checks the result
   before writing. The same patch on the same value always gives the same result.
5. `as_value` is `to_value` plus one relaxed atomic increment of a process-wide counter that
   `value_encodes()` reads; nested `to_value` calls are not counted. The counter is always on,
   so `reflect.trace_value_encodes` stays not live (a frame gate reads the counter's change).
6. `Patch`'s paths: a list index step on a struct names the field of that number, so a tuple
   struct's field (`/0`) is reached, as the text form `Path::parse` reads it.

**Tests.** `euc_reflect/tests/field_access.rs`, on a derived struct holding a nested struct, a
tuple struct, an enum with struct and tuple variants, `Vec`, `[T; N]`, `Option` and a skipped
field: `get_field_reads_nested_fields_elements_and_variants`,
`get_field_mut_writes_through_a_dyn_reference`, `set_field_writes_one_field_in_place`,
`set_field_keeps_skipped_fields_at_every_depth`, `set_field_changes_an_enum_variant`,
`set_field_grows_and_shrinks_a_list`, `an_unknown_path_is_an_error_naming_the_step`,
`a_value_of_the_wrong_type_is_an_error_and_changes_nothing`,
`a_hand_written_leaf_is_written_through_its_holder`,
`apply_patch_matches_patch_apply_on_the_value` (diffs between random pairs of values, applied
both ways, compared bit for bit), `apply_patch_is_all_or_nothing`,
`apply_patch_is_deterministic`, `a_tuple_struct_field_is_reached_by_index`,
`as_value_counts_and_equals_to_value`, `saved_bytes_do_not_change` (the binary encoding of a value
after `set_field` with its own value is the bytes before). Every existing test and golden
unchanged, REFL-14's `versioned_goldens` and REFL-06's `loc_key_goldens` among them.

**Settings.** None new. `reflect.trace_value_encodes` stays not live (step 5).

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros`; `cargo build --workspace`;
`cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** A person reviews: this adds methods to the public `Reflect` trait and changes the
bounds of the container impls (module spec, Human review required). No saved byte changes: no
`to_value` or `from_value` body changes. Nothing panics on any path or value. `Value` stays off
the tick (REFL-D4): nothing in a tick path calls the new methods.

**Built (review).** As above: `&dyn Reflect` and `&mut dyn Reflect` read and write a live
value's fields by `Path` (`get_field`, `get_field_mut`, `set_field`), apply a `Patch` in place
(`apply_patch`) and give a counted `Value` (`as_value`, `value_encodes()`). Errors are
`ReflectError::Field(FieldError)`: `NoField` and `NoElement` name the path, the walked prefix and
the type there; `Mismatch` names the path, the target's type and why the value was refused;
`NotWritable` names a hand-written value nothing above can write. Nothing panics, and a failed
write changes nothing. Provisional on: REFL-11 (`done`), whose person check on the public
`Reflect` trait carries forward.

Choices and why:
- **Hooks on `Reflect`, walks built on them.** Four small, object-safe hooks
  (`reflect_field`, `reflect_field_mut`, `reflect_element`, `reflect_element_mut`) and
  `set_value` are what a type implements; the derive, the primitives, `String`, `Vec<T>`,
  `[T; N]` and `Option<T>` do. `get_field` and the rest are provided methods over them, so a
  tool reaches one field without copying the whole value out, and a hand-written impl gets the
  walks for free. They are provided methods of `Reflect` itself, as the spec's item 1 says, not
  of the blanket `ReflectAny`, so they are callable on a concrete `T` with `Reflect` in scope.
- **`set_value` writes in place and keeps skipped fields.** It builds the new value first with
  `from_value`, so nothing is written unless the whole value fits; then a derived type writes
  each reflected field through the field's own `set_value` (`__derive::assign`), so
  `#[reflect(skip)]` fields keep their values at every depth (in nested structs, in the variant
  an enum keeps, in list elements that stay). Another enum variant, `None` to `Some`, and list
  elements past the old length take the built value. `from_value` on its own resets skipped
  fields, which is why the world's patch path cannot simply reuse it (Still open).
- **Container and generic bounds move to `FromReflect`.** `set_value` must build elements, so
  `Reflect` for `Vec<T>`, `[T; N]`, `Option<T>` and derived generic types now bounds
  `T: FromReflect` (REFL-11 had `T: Reflect` there). Every reflected type in the workspace
  implements both, and `cargo check --workspace --all-targets` passed with no other change.
- **Hand-written leaves are written through their holder.** A hand-written impl that does not
  override `set_value` refuses with `NotWritable`; `set_field` then writes its nearest holder
  that can be written (the holder's `Value` with the target replaced, then the holder's
  `set_value`), and the derive's field-by-field write takes the built field. `Entity`,
  `AssetId`, `CellDelta` and the rest therefore work as fields without changes to their crates.
- **`apply_patch` rebuilds only what the patch touches.** It takes the longest path every op
  lies in, walks as far down it as the hooks reach, applies the rebased ops to that node's
  `Value` with `Patch::apply` and writes it back with `set_value`. A one-field edit rebuilds one
  field; the result equals `Patch::apply` on the whole value, which a 2,000-case seeded test
  checks bit for bit, and it is deterministic (no hashing, no global state but the counter). An
  error is reported with the patch's own paths.
- **`as_value` counts always.** One relaxed atomic increment on a path that already allocates;
  `value_encodes()` reads it for a frame gate. `reflect.trace_value_encodes` therefore stays not
  live: nothing reads it, and counting does not depend on it.
- **A list index step names a tuple struct's field.** `Path::parse("/0")` gives an index, and a
  tuple struct's fields are named `"0"`, `"1"`; both the hooks and `Patch`'s own walk now take an
  index on a struct as the field of that number. Before, a diff of a tuple struct printed as
  text did not apply again. No bytes change.
- **Saved bytes do not change.** No `to_value` or `from_value` body changed. REFL-14's
  `versioned_goldens`, REFL-06's `loc_key_goldens` and every other test pass unchanged;
  `saved_bytes_do_not_change` writes every field with its own value and compares the binary.

Still open:
- **`euc_world`'s `CellDelta` patches** (`activate/persist.rs` `apply_patch`, and
  `activate/instances.rs`'s overrides) read a component's `Value`, `Patch::apply` it and
  `World::set_value` it back, which rebuilds the component with `from_value` and resets its
  skipped fields. With a `&mut dyn Reflect` of the component from the ECS, both become one
  `apply_patch` call that keeps skipped fields and rebuilds only the patched field. That needs
  an ECS accessor for a component as `&mut dyn Reflect` (ECS's change, not made here).
- **`euc_agent_surface`'s `args_from_json`** builds a whole `Value` from JSON by `TypeInfo` and
  then `from_value`; it is construction, which these methods do not replace. A tool that edits
  one field of a live value (`ecs.set`, the spec's agent surface) can use `set_field` or
  `apply_patch` instead of a read, patch and rebuild.
- Filed as REFL-21 (batch40-ruling-b F2): **Ranges are not checked on write.** The spec's item 10 says applying a patch checks
  `FieldAttr` ranges; the built `EditorHint::Range` is an editor hint and nothing checks it
  when writing. Whether a value outside a hint's range is refused, clamped or kept is a design
  call for the module owner.
- Hand-written impls (`Entity`, `EntityGuid`, `AssetId`, `ConditionId`, `CellDelta`,
  `ProcGraph`, lighting's) can override `set_value` with `*self = Self::from_value(value)?`
  to be written directly rather than through their holder; each is its crate's change.
- (Delegated, Decision Maker, 2026-12-08: approved, batch40-ruling-b B4.) Person check: the public `Reflect` trait gains five hooks and five provided methods, and the
  `Reflect` impls of `Vec<T>`, `[T; N]`, `Option<T>` and derived generic types bound
  `T: FromReflect` (module spec, Human review required).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B4, #771 (`670d157f`) read on main; REFL-21 filed; record `reviews/done-sweep/REFL-15.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### REFL-16 `#[script_api]` on types, resources and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-07 | done |

**Goal.** Scripting's bindgen, the graph editor's node palette and the agent catalogue need to
know which reflected types are part of the script API, at what stability and since which
version, and which of them are ECS components, resources or events, so a script can read a
resource or handle an event by name. `#[script_api]` on a public struct or enum that derives
`Reflect` records that in a `'static` `ScriptTypeInfo`, and `TypeRegistry::script_types` lists
the registered ones in path order. The attribute works the same written above or below
`#[derive(Reflect)]`, and neither macro reads the other's output. Filed by REFL-07.

**Read first.** Module spec: What to build item 18, Module rules 2 to 4. Scripting spec: What
to build items 2 and 3 (bindgen marks "functions, components, resources and events"; stability
levels) and the `ScriptApi` sketch. This spec: REFL-07 and REFL-17 (their Built paragraphs:
explicit registration, ids from paths, `stability`/`since` as `Attr`s). ECS: `euc_ecs`'s
`Component`, `Resource` and `Event` traits (plain marker traits implemented by hand; `euc_ecs`
depends on `euc_reflect`, so reflection cannot name them). Code: `euc_reflect/src/function.rs`,
`src/registry.rs`, `euc_reflect_macros/src/script_api.rs` and `src/lib.rs` (`doc_text`,
`deprecation`).

**Change.** `euc_reflect`: new `src/script_type.rs` (`ScriptTypeInfo`, `ScriptTypeKind`,
`ScriptTypeId`, `ScriptType`, `ScriptTypeError`), the script-type half of `TypeRegistry`, the
exports and the `script_api` docs in `src/lib.rs`, and `tests/script_types.rs`.
`euc_reflect_macros` (`src/script_api.rs`): the struct and enum arm of `#[script_api]` and its
refusals. No other crate changes, no new dependency, no setting; the ECS crate is not touched.

**API.**

```rust
// euc_reflect
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ScriptTypeKind {
    Value,      // plain data: parameters, returns, fields (the default)
    Component,  // `#[script_api(component)]`
    Resource,   // `#[script_api(resource)]`
    Event,      // `#[script_api(event)]`
}
impl ScriptTypeKind { pub const fn as_str(self) -> &'static str; pub fn parse(&str) -> Option<Self>; }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptTypeId(pub u64);            // FNV-1a 64 of the type's path, as `FnId`
impl ScriptTypeId { pub const fn of_path(path: &str) -> Self; }

#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct ScriptTypeInfo {
    pub type_info: fn() -> &'static TypeInfo,  // `<T as Reflect>::type_info`
    pub kind: ScriptTypeKind,
    pub attrs: &'static [Attr],                // `stability`, `since`, then `attr(..)`s
    pub doc: &'static str,
    pub deprecated: Option<Deprecation>,
}
impl ScriptTypeInfo {
    pub const fn new(type_info: fn() -> &'static TypeInfo) -> Self;
    pub const fn with_kind / with_attrs / with_doc / with_deprecated(..) -> Self;
    pub fn reflected(&self) -> &'static TypeInfo;
    pub fn path(&self) -> &'static str;        // the type's reflected path
    pub fn id(&self) -> ScriptTypeId;
    pub fn stability(&self) -> Stability;
    pub fn since(&self) -> Option<&'static str>;
    pub fn attr(&self, key: &str) -> Option<Option<&'static str>>;
}

pub trait ScriptType: Reflect {              // `#[script_api]` implements it
    const SCRIPT_TYPE: &'static ScriptTypeInfo;
}

#[non_exhaustive]
pub enum ScriptTypeError { DuplicatePath { path }, IdCollision { id, first, second } }

impl TypeRegistry {
    pub fn register_script_type<T: ScriptType>(&mut self) -> Result<ScriptTypeId, ScriptTypeError>;
    pub fn register_script_info(&mut self, info: &'static ScriptTypeInfo) -> Result<ScriptTypeId, ScriptTypeError>;
    pub fn script_types(&self) -> impl Iterator<Item = &'static ScriptTypeInfo> + '_; // path order
    pub fn script_types_of(&self, kind: ScriptTypeKind) -> impl Iterator<..> + '_;    // path order
    pub fn script_type(&self, path: &str) -> Option<&'static ScriptTypeInfo>;
    pub fn script_type_by_id(&self, id: ScriptTypeId) -> Option<&'static ScriptTypeInfo>;
    pub fn resolve_script_type(&self, name: &str) -> Result<&'static ScriptTypeInfo, NameError>;
    pub fn script_type_count(&self) -> usize;
}
```

**Steps.**
1. `#[script_api(..)]` on a struct or enum takes `stability`, `since` and `attr(..)` with
   REFL-07's grammar and defaults (`experimental`; `stable` needs `since`), and at most one of
   `component`, `resource` and `event`. `path`, `call`, `skip` and `context` are refused with
   the reason (a type's path is pinned with `#[reflect(path)]`). A type that is not `pub`, a
   generic type and a union are refused, naming the type.
2. The attribute emits the item unchanged and `impl euc_reflect::ScriptType for T` whose
   constant holds `<T as Reflect>::type_info`, the kind, `stability` and `since` as `Attr`s
   ahead of the `attr(..)`s, the doc comment and Rust's `#[deprecated]`. It reads only the item's
   own tokens and the derive reads nothing of it, so the order of the two attributes does not
   matter and the derive declares no `script_api` helper (which would clash with the attribute's
   name). A type without `Reflect` fails `ScriptType`'s supertrait bound at the type.
3. `TypeRegistry::register_script_type::<T>()` adds `T` with `register_nested` and lists its
   `ScriptTypeInfo` by path in a `BTreeMap`; the same info twice keeps one entry, a different
   info at a registered path is `DuplicatePath` and two paths with one id `IdCollision`, both
   leaving the registry as it was. Nothing is registered before `main`.
4. `script_types()` and `script_types_of(kind)` iterate in path order; `script_type`,
   `script_type_by_id` and `resolve_script_type` (`resolve_name`'s rule) look one up.
5. The type's `TypeInfo`, its `Reflect` behaviour and every function-side API are unchanged.

**Tests.** `euc_reflect/tests/script_types.rs`, over generic fixture types:
`a_marked_type_is_listed_with_its_attrs` (the gate), `the_attribute_works_above_or_below_the_derive`,
`script_types_list_in_path_order_whatever_the_registration_order`,
`resources_events_and_components_say_which_they_are`, `an_unmarked_kind_is_a_value`,
`registering_a_type_twice_keeps_one_entry`, `a_different_info_at_a_registered_path_is_refused`,
`registering_a_script_type_registers_what_it_reaches`, `a_pinned_path_names_the_script_type`,
`ids_are_fnv1a_of_the_path_and_pinned_by_a_golden`, `deprecation_and_docs_are_read`,
`resolve_script_type_takes_a_path_or_a_unique_short_name`,
`an_enum_and_a_tuple_struct_can_be_marked`, `the_type_still_reflects_as_written`. A unit test of
the id-collision path in `registry.rs` and parser unit tests in `script_api.rs` (every refusal
names the type). Compile-fail doctests on `script_api`: a type without `Reflect`, a generic
type, two kinds, `path` on a type, a private type; REFL-07's and REFL-17's doctests stay.

**Settings.** None. Nothing here runs on the tick or has a value a person tunes.

**Done when.** From `engine/`: `cargo test -p euc_reflect -p euc_reflect_macros`,
`cargo run -p xtask -- check-plan`, and `cargo run -p xtask -- ci`.

**Review.** Ids and order do not depend on compile, link or hasher order. Neither macro depends
on the other's output or order. Every refusal names the type. No ECS type or trait in
`euc_reflect`. The registry's type and function behaviour and every existing test are
unchanged. No serde type in a public signature (Module rule 4).

**Built (review).** As above. `euc_reflect/src/script_type.rs` holds `ScriptTypeInfo`,
`ScriptTypeKind`, `ScriptTypeId`, `ScriptType` and `ScriptTypeError`; `TypeRegistry` gains
`register_script_type`, `register_script_info`, `script_types`, `script_types_of`,
`script_type`, `script_type_by_id`, `resolve_script_type` and `script_type_count`; `FnId` and
`ScriptTypeId` share one private FNV-1a function. `#[script_api]` takes structs and enums
(`expand_type` in `euc_reflect_macros/src/script_api.rs`) and refuses `component`, `resource` and
`event` on functions, blocks and methods. Tests: the fourteen in `tests/script_types.rs` named
under Tests, `two_script_types_with_one_id_are_refused_naming_both` in `registry.rs`, the
`script_type.rs` unit tests, the parser tests `type_refusals_name_the_type`,
`kinds_are_refused_on_functions_blocks_and_methods` and
`a_type_gets_script_type_and_keeps_its_tokens`, a runnable doctest and six `compile_fail`
doctests on `script_api` (no `Reflect`, generic, two kinds, `path`, private, a kind on a
function), each checked by hand to fail for its own reason. REFL-07's and REFL-17's doctests and
tests are unchanged. Also: `#[derive(Reflect)]`'s impls carry `#[allow(deprecated)]`, so a
`#[deprecated]` type no longer warns at its own derive (found by the deprecation fixture).
Provisional on: REFL-07 and REFL-17 (done).

Choices and why:
- **A separate `ScriptTypeInfo`, not attrs on the `TypeInfo`.** The derive writes `TypeInfo`
  and the attribute writes `impl ScriptType`, each from the item's own tokens. If the attribute
  wrote into the `TypeInfo` it would have to run before the derive (order-dependent), or the
  derive would need a `script_api` helper attribute, which clashes with the attribute macro's
  name wherever both are in scope. Two impls from two macros have neither problem, and the
  reflected description of a type does not change when it joins the script API.
- **`ScriptType: Reflect`.** A type without `Reflect` is refused by the compiler with
  `Reflect`'s own "is not a reflected type" message at the type, no macro check needed.
- **A typed kind, not an attr.** `ScriptTypeKind` (`Value`, `Component`, `Resource`, `Event`,
  `#[non_exhaustive]`) is what bindgen switches on; stability and since stay `Attr`s as item 18
  says, read through `stability()` and `since()` like `FnInfo`'s. `component` is included
  because the scripting spec's item 2 marks components too; `Value` is the default so a plain
  data type needs no word.
- **The kind is recorded, not checked against the ECS.** `euc_ecs` depends on `euc_reflect`, so
  reflection cannot name `Resource` or `Event`, and generated code naming `::euc_ecs` would break
  crates that do not link it. The check belongs on the ECS side (see Still open).
- **The type's path, and an id like `FnId`.** A script type's path is its reflected path (pinned
  with `#[reflect(path)]`; `#[script_api(path)]` on a type is refused so there is one pin), so
  a type's methods and the type share one prefix. `ScriptTypeId` is FNV-1a 64 of the path with
  `LocKey`'s constants, pinned by a golden, for saved graphs and bindings that want a number;
  collisions are refused naming both paths, as for functions.
- **`pub`, non-generic, struct or enum.** As for functions: the script API is public, and a
  script names one concrete type. A generic type can be exposed through a non-generic wrapper.
- **Explicit registration** (`register_script_type::<T>()`), as REFL-07: nothing before `main`,
  no new crate. Registering a script type registers it and what it reaches as reflected types,
  but only `T` as a script type: a field's type is not in the script API unless marked.
- **The constant is a `&'static ScriptTypeInfo`**, so `register_script_type` needs no promotion
  of a generic associated constant, and a tool can hold a `&'static` list of them.
- **`#[allow(deprecated)]` on the generated impl** (and on the derive's), so marking a
  deprecated type, which a stable API must be able to do, is warning-free under `-D warnings`.

Still open:
- No engine crate marks a type yet; the first adopters come with SCRIPT-05's bindgen.
- ECS owner: tying `ScriptTypeKind::Resource`, `Event` and `Component` to `euc_ecs`'s own
  traits needs an ECS-side hook, for example a `World`/`App` helper
  `register_script_resource::<T: Resource + ScriptType>()` (and the event and component ones)
  that asserts the kind and registers the type, or a debug check that every registered script
  resource is a world resource. Reflection cannot do this without a dependency on ECS.
- Script types in the schema export and the agent catalogue: added to REFL-18's scope.
- A per-crate list of every marked type, if a game wants one, can be added later without
  changing `ScriptTypeInfo` (as for functions).
- (Delegated, Decision Maker, 2026-12-08: approved, batch40-ruling-b B5.) Person check: the public API this adds to `euc_reflect` (`ScriptType`, `ScriptTypeInfo` and
  its builders, `ScriptTypeKind` and its spellings, `ScriptTypeId`, `ScriptTypeError`, and the
  `TypeRegistry` methods above), the `#[script_api(component | resource | event)]` spellings,
  and the id contract: `ScriptTypeId` is FNV-1a 64 of the type's reflected path, pinned by a
  golden in `tests/script_types.rs`.
- (Delegated, Decision Maker, 2026-12-08: met, REFL-18's scope names them.) Person check: REFL-18's scope gained the registry's script types.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B5, #805 (`8f76ffd7`) read on main; record `reviews/done-sweep/REFL-16.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### REFL-17 Calling a reflected function through `Value`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-07 | done |

**Goal.** A tool that holds only an `FnInfo` and some `Value`s can call the function: the graph
interpreter (`script.graph.interpret_in_pie`), agent tools and a console, none of which can use
the host shims bindgen generates. A function opts in with `#[script_api(call)]`; it then gets a
type-erased thunk that builds each parameter with `FromReflect`, takes its host context
parameters (a `&mut World` or a resource the host supplies, marked on the parameter and not
passed by a script) from the frame, downcasts the receiver from a `&mut dyn Reflect`, calls the
function and returns its result as a `Value`. A function that returns `Result<T, E>` is
recorded as fallible with `T` as its return; through the call, an `Err` is a `ReflectError`. A
function that does not ask for `call` has nothing generated and costs what it did.

**Read first.** This spec: REFL-07 (its Built paragraph: strict signatures, no call thunk) and
REFL-11 (`FromReflect`, `ReflectAny`, `downcast_mut`). Module spec: What to build items 2 and 18,
the `FnInfo` sketch, Module rules 1, 2 and 4. Scripting spec: "Visual scripting" (the
interpreter's typed arena per invocation) and What to build item 2 (bindgen's host shims, which
this does not replace). `euc_reflect/src/function.rs`, `src/lib.rs` (`Reflect`, `FromReflect`,
`Value`, `ReflectError`), `src/field.rs` (`FieldError`'s shape), `euc_reflect_macros/src/script_api.rs`.

**Change.** `euc_reflect`: new `src/call.rs` (`CallFrame`, `ContextSlot`, `ContextInfo`,
`CallError`, `CallFn` and the hidden helpers the thunk calls), `FnInfo` gains `context`,
`fallible` and `call` with their builders and `FnInfo::call`, `ReflectError::Call`, the exports
in `src/lib.rs`, and `tests/script_call.rs` and `tests/call_alloc.rs`. `euc_reflect_macros`
(`src/script_api.rs`): the `call` argument, `#[script_api(context)]` on a parameter, `Result`
returns, and the thunk. No other crate changes and no new dependency; no setting.

**API.**

```rust
// euc_reflect
pub type CallFn = fn(&FnInfo, &mut CallFrame<'_, '_>) -> Result<Value, ReflectError>;

pub struct CallFrame<'a, 'c> { /* receiver, &'a mut [Value], &'a mut [ContextSlot<'c>] */ }
impl<'a, 'c> CallFrame<'a, 'c> {
    pub fn new(args: &'a mut [Value]) -> Self;                       // a script's arguments, in order
    pub fn with_receiver(self, receiver: &'a mut dyn Reflect) -> Self;
    pub fn with_receiver_ref(self, receiver: &'a dyn Reflect) -> Self; // enough for `&self`
    pub fn with_context(self, slots: &'a mut [ContextSlot<'c>]) -> Self;
    pub fn args(&self) -> &[Value];                                   // `&mut T` arguments written back
}
pub struct ContextSlot<'c> { /* TypeId, type name, &'c mut dyn Any or &'c dyn Any */ }
impl<'c> ContextSlot<'c> {
    pub fn new<T: Any>(value: &'c mut T) -> Self;
    pub fn shared<T: Any>(value: &'c T) -> Self;
    pub fn type_name(&self) -> &'static str;
}
#[non_exhaustive] pub struct ContextInfo { pub name, pub type_name, pub pass: Pass,
    pub type_id: fn() -> TypeId }
#[non_exhaustive] pub enum CallError {
    NotCallable { path }, Arity { path, expected, found },
    Argument { path, param, index, message },                // a value FromReflect refused
    MissingReceiver { path }, UnexpectedReceiver { path }, ReceiverNotMutable { path },
    ReceiverType { path, expected, found },                  // the downcast failed
    MissingContext { path, param, type_name }, ContextNotMutable { path, param, type_name },
    ContextOverlap { path, first, second },                  // two parameters, one slot
    Failed { path, message },                                // the function's own `Err`
}
pub enum ReflectError { /* … */ Call(CallError) }

impl FnInfo {
    pub context: &'static [ContextInfo];   // host context parameters, in order; not in `params`
    pub fallible: bool;                    // returns `Result<ret, E>`
    pub call: Option<CallFn>;              // only with `#[script_api(call)]`
    pub const fn with_context(self, context: &'static [ContextInfo]) -> Self;
    pub const fn with_fallible(self) -> Self;
    pub const fn with_call(self, call: CallFn) -> Self;
    pub fn is_callable(&self) -> bool;
    pub fn call(&self, frame: &mut CallFrame<'_, '_>) -> Result<Value, ReflectError>;
}
```

**Steps.**
1. `#[script_api(call)]` on a function or a block asks for the thunk; on a block it covers every
   `pub fn` in it, and a method may ask by itself. Without it nothing new is generated: the
   `FnInfo` has `call: None` and `FnInfo::call` is `CallError::NotCallable`.
2. `#[script_api(context)]` on a parameter marks a host context parameter. It is `&T` or
   `&mut T` of a `'static` type that need not be reflected (`euc_ecs::World`, a resource); it is
   recorded in `FnInfo::context` with its name, type text, pass and `TypeId`, and left out of
   `params`, `signature()` and the arguments a frame carries. The attribute is taken off the
   parameter, so the function compiles as written. By value, or on a receiver, it is refused.
   Reflection never names an ECS type: the host puts its `World` in a `ContextSlot` and the
   thunk finds it by `TypeId`.
3. `Result<T, E>` returns, with both arguments written, are allowed on every marked function
   (the REFL-07 refusal goes): `ret` records `T` (none for `()`), `fallible` is set, and
   `signature()` ends `-> Result<T>` (`-> Result<()>`). A `Result` with one argument (an alias
   such as `io::Result<T>`) is refused with a message asking for both. A `Result` parameter
   stays refused. With `call`, `E: Display` and an `Err` becomes `CallError::Failed` with its
   text.
4. The thunk checks everything before it calls: the receiver (present for a method with
   `self`, absent otherwise, mutable for `&mut self`, and of the owner type by
   `downcast_ref`/`downcast_mut`), the argument count against `params`, each context
   parameter's slot (the first slot of its `TypeId`, mutable for `&mut T`, and not the slot of an
   earlier parameter), and each argument through `FromReflect`; the first failure is returned and
   the function does not run. A `&T` or `&str` argument is built and lent; a `&mut T` argument is
   built, lent, and written back into the frame's `Value` after the call. A `self` receiver is
   rebuilt from the receiver's `Value` (no `Clone` bound), and the receiver is left as it was.
   The result is the return's `Value`, `Value::Unit` for `()`.
5. No allocation per call beyond what the `Value`s need: the frame borrows its arguments and
   slots, context slots are found by a linear scan over the borrowed slice and split with
   `get_disjoint_mut`, and an error's text is built only when there is one.
6. A panic in the function is not caught: the thunk is a plain call, as a Rust caller's is.

**Tests.** `euc_reflect/tests/script_call.rs`, over generic fixture functions and types:
`a_function_that_does_not_ask_is_not_callable`, `a_free_function_is_called_through_values`,
`ref_and_str_arguments_are_built_and_lent`, `a_mut_argument_is_written_back`,
`the_argument_count_is_checked_before_the_call`, `a_mismatched_argument_names_the_parameter`,
`an_err_is_a_call_error_and_ok_is_reflected`, `a_fallible_function_records_its_ok_type`,
`context_comes_from_the_frame_not_the_arguments`,
`a_missing_or_shared_context_is_refused_naming_the_parameter`,
`two_context_parameters_of_one_type_are_refused`, `receivers_are_downcast_from_dyn_reflect`,
`a_receiver_of_another_type_is_refused`, `a_missing_or_extra_receiver_is_refused`,
`a_by_value_receiver_is_rebuilt_and_left_unchanged`,
`a_block_marked_call_makes_every_public_method_callable`. `tests/call_alloc.rs` (its own
binary, with `euc_memory::CountingAllocator`): `a_call_with_number_arguments_allocates_nothing`.
Parser unit tests for the new refusals; compile-fail doctests on `script_api`: a context
parameter by value, a one-argument `Result`, `call` on a function whose `Err` is not `Display`;
the nine REFL-07 doctests stay.

**Settings.** None. A call is a tool path; nothing here has a value a person tunes.

**Done when.** From `engine/`: `cargo test -p euc_reflect -p euc_reflect_macros`,
`cargo run -p xtask -- check-plan`, and `cargo run -p xtask -- ci`.

**Review.** Nothing generated without `call`; every refusal at compile time names the function
and the parameter; every run-time failure is a `CallError` naming the function's path and, where
there is one, the parameter, and leaves the function unrun. No `unsafe` (the crate forbids it).
The registry's behaviour, `signature()` for infallible functions, and every REFL-07 test are
unchanged. No ECS type in `euc_reflect`. No serde type in a public signature.

**Built (review).** As above. `euc_reflect/src/call.rs` holds `CallFrame`, `ContextSlot`,
`ContextInfo`, `CallError`, `CallFn`, `FnInfo::call` and `is_callable`, and the hidden helpers
the thunk calls (exported as `euc_reflect::__call`, `#[doc(hidden)]`); `FnInfo` gains
`context`, `fallible` and `call` with `with_context`, `with_fallible` and `with_call`;
`ReflectError::Call(CallError)` is new. `#[script_api]` takes `call`, reads
`#[script_api(context)]` off parameters, records `Result<T, E>` returns as fallible, and with
`call` emits the thunk as a nested `fn` in the `FnInfo` constant. Tests: the sixteen in
`tests/script_call.rs` named under Tests, `tests/call_alloc.rs` (a hundred calls of a
`&mut self` method with a context parameter and a number argument allocate nothing), the parser
tests (`refusals_name_the_function_and_the_parameter` gains the new refusals,
`call_generates_a_thunk_and_only_call_does`), a runnable doctest on `script_api` and three new
`compile_fail` doctests (a context parameter by value, `io::Result<T>`, `call` with an error
that is not `Display`), each checked by hand to fail for its own reason with the error on the
type. The nine REFL-07 doctests and every REFL-07 test are unchanged. Provisional on: REFL-07
(review).

Choices and why:
- **`call` is opt-in, per function or per block.** The outline asks for nothing generated
  unless asked; a thunk is code in the caller's crate and a `FromReflect` bound on every
  parameter, which a function bindgen alone reads does not need. A method can ask by itself;
  a block's `call` covers all its methods (no per-method opt-out: none is needed yet).
- **The thunk takes its own `FnInfo`** (`fn(&FnInfo, &mut CallFrame)`), so it needs no way to
  name itself (a method's `FnInfo` is an element of a trait constant) and errors carry the
  function's path without a second copy.
- **Context by `TypeId` in borrowed slots.** `ContextSlot::new(&mut world)` lends any `'static`
  value, mutable or shared; the thunk finds each context parameter's first slot of its type
  with a linear scan and splits the slice with `get_disjoint_mut`, so two context parameters
  are two distinct borrows with no `unsafe` and no allocation, and a frame can be called again.
  Reflection never names `World`: the ECS side needs no trait or hook, it lends its `World`.
  Two context parameters of one type are refused at run time (`ContextOverlap`), since a
  macro cannot compare types.
- **`CallFrame` has two lifetimes** (`'a` for the borrows of the arguments, receiver and slot
  slice, `'c` for what the slots lend). `&mut [ContextSlot<'c>]` is invariant in `'c`, so one
  lifetime would lock the slots for their whole life; both are elided at every use.
- **Arguments are `&mut [Value]` and `&mut T` arguments are written back.** A script that
  passes a value to a `&mut T` parameter sees what the function did to it, which is the only
  meaning a value-passing caller can give `&mut`; a `&T` argument is not touched.
- **Receivers.** `with_receiver(&mut dyn Reflect)` or `with_receiver_ref(&dyn Reflect)`;
  `&self` takes either, `&mut self` refuses a shared one, and the downcast failing is
  `ReceiverType` naming both type paths. A `self` receiver is rebuilt from its `Value`
  (`FromReflect`), not cloned or moved: no `Clone` bound and the host keeps its value.
- **`Result` returns everywhere, `E: Display` only with `call`.** Recording a function as
  fallible needs nothing of `E`; turning an `Err` into `CallError::Failed` needs its text.
  `Result` is recognised by its last path segment with exactly two type arguments; an alias
  with one is refused, so the error type is always written. `signature()` gains
  `-> Result<T>` only for fallible functions, so no existing signature changes.
- **Everything is checked before the call:** receiver, argument count, every context slot,
  then every argument; the first failure is returned and the function does not run. A panic
  in the function is not caught (the crate has no `catch_unwind`, and a Rust caller would not
  catch it either).
- **`as_value` for the return, write-backs and a rebuilt receiver**, so calls count in
  `value_encodes()` as the slow path they are.

Still open:
- Wiring: the graph interpreter's host calls through `FnInfo::call` (SCRIPT-18, filed) and an
  agent tool that calls a registered function (SCRIPT-19, filed). The engine has no console
  module; a console that calls functions is a follow-up for whichever module owns it.
- Named arguments: the frame takes arguments in `params` order; a tool that has names maps
  them through `FnInfo::params`. A helper can be added without changing the frame.
- A context parameter of a trait-object type (`&mut dyn Commands`) cannot be found by
  downcast from `dyn Any`; a host that needs one lends a concrete type that holds it.
- A method on a component that also wants `&mut World` as context cannot be called with the
  component borrowed out of that world; an ECS-side helper (take the component out, call, put
  it back, or a command buffer as context) is ECS's change.
- Person check (delegated, Decision Maker, 2026-11-29): accepted as built, reviews/done-sweep/batch31-ruling.md P5. The public API this adds to `euc_reflect` (`CallFrame`, `ContextSlot`,
  `ContextInfo`, `CallError`, `CallFn`, `FnInfo::call`, `is_callable`, `FnInfo::context`,
  `fallible`, `call` and their builders, `ReflectError::Call`), the `#[script_api(call)]` and
  `#[script_api(context)]` spellings, and `signature()`'s `-> Result<T>` form for fallible
  functions (a compat checker's input).
- Person check (delegated, Decision Maker, 2026-11-29): accepted as built, reviews/done-sweep/batch31-ruling.md P5. `ReflectError` is not `#[non_exhaustive]` and gains a variant; no crate in the
  workspace matches it exhaustively.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 6; the public API, the spellings and `ReflectError` accepted as built (P5); record `reviews/done-sweep/REFL-17.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### REFL-18 Functions in the schema export and the agent catalogue

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REFL-07 | done |

**Scope.** The registry's functions in the schema export (`FnInfo` as JSON: path, id,
signature, parameters with their types' schemas, stability, since, docs, deprecation, in path
order) and the engine-mcp catalogue (a read-only tool or resource listing them), so agents see
the script API before SCRIPT-05's `script.api` exists. The registry's script types (REFL-16:
path, id, kind, stability, since, docs, deprecation and the type's schema, in path order) go in
beside them. The tool lives in the agent-surface
crates, not here. Filed by REFL-07.

**Spec.** Module spec item 13 and `SchemaExport`; engine-mcp spec; scripting spec's agent
surface row `script.api`.

**Goal.** A tool holding a `TypeRegistry` writes one JSON document that lists the registry's
reflected types as JSON Schema 2020-12, its script types (REFL-16) and its script API functions
(REFL-07, REFL-17), each in path order, with stable ids and the same bytes on every build. The
engine-mcp half (a read-only tool or resource that serves it) is split into MCP-35, since the
agent-surface crates have their own owner.

**Read first.** Module spec: What to build items 11, 14 and 18, the `SchemaExport` sketch, "Data
formats and schemas" (JSON Schema 2020-12, `$id`), the engine-mcp interface row, Module rules 2
and 4. Engine-mcp spec: "Resource URIs" (`euc://schema/<type_name>`) and the catalogue export
(MCP-09). This spec: the Built paragraphs of REFL-07, REFL-16 and REFL-17. Code:
`euc_reflect/src/registry.rs` (`TypeInfo::json_schema`, `json_type`, `TypeRegistry`),
`src/function.rs` (`FnInfo`, `signature_type`), `src/script_type.rs`, `src/patch.rs` (`to_json`:
how a `Value` reads as agent JSON).

**Change.** `euc_reflect`: new `src/schema.rs` (`SchemaExport`, `JSON_SCHEMA_DIALECT`,
`TypeRegistry::schema_export`), its exports in `src/lib.rs`, `tests/schema_export.rs` and the
golden `tests/goldens/schema_export.json`. No other crate changes, no new dependency, no setting.
`TypeInfo::json_schema` (what ECS agent tools send today) is unchanged.

**API.**

```rust
// euc_reflect
pub const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

pub struct SchemaExport<'r> { /* the registry */ }
impl<'r> SchemaExport<'r> {
    pub const FORMAT: &'static str = "euc.reflect.schema_export";
    pub const VERSION: u32 = 1;
    pub fn new(registry: &'r TypeRegistry) -> Self;
    pub fn to_json(&self) -> String;            // canonical text, trailing newline
    pub fn schema_id(info: &TypeInfo) -> String; // euc://schema/<path>/<version>
}
impl TypeRegistry { pub fn schema_export(&self) -> SchemaExport<'_>; }
```

The document (keys sorted in the text):

```text
{ "format": "euc.reflect.schema_export", "version": 1,
  "types":        [{path, name, kind, version, attrs, schema}],                  // path order
  "script_types": [{path, id, kind, stability, since, attrs, doc, deprecated, schema}],
  "functions":    [{path, id, name, owner, receiver, signature, params: [{name, type, pass,
                    schema}], returns: {type, schema} | null, fallible, callable,
                    context: [{name, type, pass}], stability, since, attrs, doc, deprecated}] }
```

**Steps.**
1. `types` lists every registered type and every struct, tuple struct and enum that a listed
   type, a script type or a function's owner, parameters and return reach (through fields,
   variant fields and container elements), by path, so every `$ref` in the document resolves
   inside it. Containers are never listed.
2. A listed type's `schema` is JSON Schema 2020-12 with `$schema`, `$id`
   (`euc://schema/<path>/<version>`) and `title`. A struct or tuple struct is an object with a
   property per field, `required` unless `#[reflect(default)]`, `additionalProperties: false`;
   an enum is `oneOf` its variants as agent JSON writes them (`{variant, payload}`, payload
   `null` or the variant's fields). Field hints: range as `minimum`/`maximum`, unit as
   `x-euc-unit`, step as `x-euc-step`, hidden as `x-euc-hidden`, read-only as `readOnly`; the
   doc comment, else the tooltip, as `description`.
3. Wherever a type appears inside a schema or a signature: a struct, tuple struct or enum is
   `{"$ref": <its $id>}`, so a type that holds itself needs no special case; a list is an
   `array` of its element's schema; an option is `oneOf` `Some` and `None`; the crate's own
   primitives map to `boolean`, `integer`, `number`, `string`; any other leaf accepts any value.
4. Script types and functions carry what their infos say, with ids as 16-digit hex strings
   (JSON numbers do not hold every `u64`), `type` as `signature_type`, and host context
   parameters by name, type and passing, without a schema (they are not reflected).
5. The text is written by a small canonical writer (keys sorted, two-space indent, trailing
   newline) rather than through `serde_json`'s map order, which a `preserve_order` feature
   unified from another crate would change.

**Tests.** `euc_reflect/tests/schema_export.rs`, over generic fixtures (a stable script type
with hints, a pinned versioned resource, an event enum, a self-holding tree reached only from a
signature, a tuple struct, an annotated `impl` block, free, pinned, deprecated, fallible and
context-taking functions): `the_export_matches_its_golden` (`EUC_BLESS=1` rewrites it),
`the_same_registry_exports_the_same_bytes_whatever_the_registration_order`,
`the_document_names_its_format_and_version`, `functions_and_script_types_list_in_path_order`,
`a_function_entry_carries_its_path_id_signature_and_attrs`,
`parameters_carry_their_types_schemas`, `methods_fallible_returns_and_context_are_exported`,
`a_script_type_entry_carries_its_kind_id_and_schema`,
`type_schemas_are_json_schema_with_stable_ids_and_hints`,
`every_ref_resolves_to_a_listed_type_and_a_type_that_holds_itself_is_listed_once`. Unit tests in
`schema.rs`: the canonical writer, an empty registry's document, primitive mappings.

**Settings.** None. Nothing here runs on the tick or has a value a person tunes.

**Done when.** From `engine/`: `cargo test -p euc_reflect`, `cargo run -p xtask -- check-plan`,
and `cargo run -p xtask -- ci`.

**Review.** The bytes do not depend on registration, compile, link or hasher order, or on
`serde_json`'s features. Every `$ref` resolves in the document. No serde type in a public
signature (Module rule 4). The registry's existing behaviour and every existing test and golden
are unchanged.

**Built.** As above: `SchemaExport` and `JSON_SCHEMA_DIALECT` in
`euc_reflect/src/schema.rs`, `TypeRegistry::schema_export`, the ten tests in
`tests/schema_export.rs` named under Tests, the three `schema.rs` unit tests, and the golden
`tests/goldens/schema_export.json` (a new file; no existing golden changed). Provisional on: REFL-07, REFL-16 and REFL-17 (done); the document's shape follows their `FnInfo` and
`ScriptTypeInfo`, so a change there is a version bump here.

Choices and why:
- **A new versioned document, not a change to `TypeInfo::json_schema`.** There was no
  registry-level export to extend: the only schema output is `TypeInfo::json_schema`, which ECS's
  agent tools send as component schemas and which maps a nested struct to `string`. Changing it
  would change what the agent surface sends (another owner's crates), so the export has its own
  schema writer and starts at `version` 1 with a `format` name; a reader refuses a document it
  does not know. Aligning ECS's tool schemas with the export's is left to that owner.
- **Types once, by `$ref`.** A struct or enum is listed once with `$id`
  `euc://schema/<path>/<version>` (item 11's form, with the path as the name since ECS-22) and
  referenced everywhere else, so the document stays small, recursive types are finite and the
  ids are the ones engine-mcp's `euc://schema/*` resource will serve. Types a signature reaches
  are listed even if never registered, so every `$ref` resolves.
- **Schemas match agent JSON.** Enums and options are `{variant, payload}` objects, as
  `patch::to_json` writes a `Value`, so an agent can build an argument from the schema.
- **Ids as hex strings**, as `FnId` and `ScriptTypeId` print, since JSON numbers lose `u64`
  precision (the module spec's "`f64` in JSON" risk).
- **Canonical text, not `serde_json`'s order.** Sorted keys from our own writer keep the golden
  stable whatever features cargo unifies into `serde_json`. The public API returns a `String`
  (Module rule 4).
- **No `xtask schema` or file writer yet.** The module spec's `registry.json` per crate needs a
  registry a build step can fill, and no engine crate marks a function or script type yet
  (SCRIPT-05's bindgen is the first adopter); `to_json` is what that step will write.

Still open:
- MCP-35: the read-only engine-mcp tool or resource that serves this document (and one type's
  schema as `euc://schema/<path>`), waiting for the agent-surface owner.
- `xtask schema` and the per-crate and merged `registry.json` (item 14), once a build fills a
  registry; the schema hash (item 13) is not in the document yet; adding it is a version bump.
- `TypeInfo::json_schema` (ECS agent tools) still maps nested types to `string`; moving it onto
  the export's writer changes the agent surface's schemas and is that owner's change.
- Person check: the public API this adds to `euc_reflect` (`SchemaExport`, `FORMAT`, `VERSION`,
  `to_json`, `schema_id`, `JSON_SCHEMA_DIALECT`, `TypeRegistry::schema_export`) and the
  document's shape at version 1 (keys, `$id` form, hex ids, enums as `{variant, payload}`,
  `x-euc-step` and `x-euc-hidden` beside item 11's `x-euc-unit`).
- Person check: the new golden `tests/goldens/schema_export.json`.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B8; record `reviews/done-sweep/REFL-18.md`.

### REFL-19 Math types in reflection and script vector pins

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-07, REFL-17, SCRIPT-18 | done |

**Goal.** The core `euc_math` value types reflect: `Vec2`, `Vec3`, `Vec4`, `Quat`, `Transform`,
`DVec3` and `WorldPos` implement `Reflect` and `FromReflect` with stable paths
(`euc_math::Vec3`), named fields, field access and in-place writes, so components, settings,
agents, patches and `#[script_api]` functions can carry them. A `#[script_api(call)]` function
that takes or returns a `Vec3` becomes a graph node with `Vec3` pins (SCRIPT-18's one map), and a
graph calling it runs with no allocation per call once warm, as number calls already do.

**Read first.** Module spec (reflection): Depends on, "Crates that cannot depend on us" (math's
impls live here), the paragraph on math types under the API sketch, Data formats (RON, JSON),
What to build item 1. Math spec: Depends on, Data formats (layouts, text form as RON tuples,
quaternions as `(x, y, z, w)`, `WorldPos` at full `f64` precision), Integration points
(reflection row). Scripting spec: "Visual scripting", What to build item 14 (pin types from
`euc_reflect`). This spec: REFL-11 (`FromReflect`), REFL-15 (`set_value`, field access) and
REFL-17 (its Built paragraph: `CallFrame`, the thunk, `as_value` for returns). Scripting build
spec SCRIPT-18 (its Built paragraph and "Still open": `Vec3` has no `Reflect` impl).
`euc_math/src/lib.rs` (`Vec2`, `Vec3`, `DVec3`, `Quat`, `Transform`, `WorldPos`),
`euc_math/src/matrix.rs` (`Vec4`); `euc_reflect/src/lib.rs` (the primitive impls,
`set_by_building!`, `__derive`), `src/call.rs`; `euc_reflect_macros/src/script_api.rs`
(`thunk_tokens`); `euc_script/src/reflected.rs`, `src/interp.rs` (`Scratch`, `IrOp::HostCall`),
`src/graph.rs` (`PinType`, `Literal::Vec3`), `tests/reflected_alloc.rs`. `engine/layers.ron`.

**Change.** `euc_reflect`: depends on `euc_math` (`Cargo.toml`); new `src/math.rs` (the impls);
`Reflect::to_value_in`; `CallFrame::with_result` and the result slot in `src/call.rs`;
`tests/math.rs` and `tests/math_alloc.rs`. `euc_reflect_macros` (`src/script_api.rs`): the thunk passes the frame's result
slot to `__ret`, `__ret_result` and `__ret_result_unit`. `euc_script`: `Vec3` in the map in
`src/reflected.rs`, arguments and the result written into reused values, the result slot in
`src/interp.rs`'s `Scratch`; tests in `tests/reflected_calls.rs` and `tests/reflected_alloc.rs`.
`engine/layers.ron`: the peer edge `("euc_reflect", "euc_math")`. No new third-party crate; no
setting.

**API.**

```rust
// euc_reflect: Reflect and FromReflect for these euc_math types, each a `TypeKind::Struct`
// whose path is `euc_math::<Name>`:
//   Vec2 { x, y }, Vec3 { x, y, z }, Vec4 { x, y, z, w }, Quat { x, y, z, w }  (f32 fields)
//   DVec3 { x, y, z }, WorldPos { x, y, z }                                    (f64 fields)
//   Transform { translation: Vec3, rotation: Quat, scale: Vec3 }

pub trait Reflect {
    /// Writes the value into `out`, reusing `out`'s storage where its shape already matches.
    /// Default: `*out = self.to_value()`. A hook, like `to_value`.
    fn to_value_in(&self, out: &mut Value) { *out = self.to_value(); }
    // …
}

impl<'a, 'c> CallFrame<'a, 'c> {
    /// The call writes its result into `out` (through `to_value_in`) and returns `Value::Unit`.
    pub fn with_result(self, out: &'a mut Value) -> Self;
}
```

**Steps.**
1. The edge. Reflection's spec lists math under Depends on and math's spec puts its `Reflect`
   impls in reflection, which depends on math; both are L0. `euc_reflect` takes `euc_math` as a
   plain dependency (math has none of its own, so there is no feature to gate) and
   `layers.ron` gains the peer edge.
2. The shape. Each type is a struct with named fields, as `#[derive(Reflect)]` would describe it:
   `TypeInfo` with `FieldInfo::with_type_info` per field, `Value::Struct` named by the short
   name, `reflect_field` and `reflect_field_mut` by field name, `set_value` by building first.
   `WorldPos` reflects as `{ x, y, z }` in `f64`, not as a newtype around `DVec3`, so a position
   reads the same to agents and patches whatever its Rust layout. Each path is `euc_math::<Name>`,
   pinned in the impl, so it never follows a module move inside `euc_math`.
3. `Reflect::to_value_in` writes over an existing `Value`. Math types override it: when `out` is
   already a struct of the same name and fields, only the numbers change, so a reused value
   allocates nothing. `__write_back` uses it for `&mut T` arguments.
4. The result slot. `CallFrame::with_result(&mut Value)` makes the thunk write the result into
   the slot through `to_value_in` (counted in `value_encodes()`, as `as_value` is) and return
   `Value::Unit`; without one, a call returns its `Value` as before. The thunk gets the slot from
   `__parts` beside the receiver, arguments and context.
5. The pin map. `reflected_pin_type` maps `euc_math::Vec3` to `PinType::Vec3`; an argument is
   written into the reused argument value with `to_value_in`, and the result is read from the
   interpreter's reused result slot with `FromReflect`. The argument buffer keeps its values
   between calls instead of clearing them, so their storage is reused.
6. No other pin types. The scripting spec says pin types come from `euc_reflect` but lists none;
   the graph's pins are `Exec`, `Bool`, `Int`, `Float`, `Vec3` and `Entity`. `Quat`,
   `Transform`, `Vec2`, `Vec4` and `WorldPos` reflect but have no pin, so a function that takes
   one is refused when added, naming the type, as now. Adding pins for them is its own WP.

**Tests.** `euc_reflect/tests/math.rs`: `each_math_type_round_trips_through_value` (value
and binary, reflected twice to the same bytes, with values chosen to have no short decimal form;
JSON as objects), `math_types_have_stable_paths_and_fields`, `fields_are_read_and_written_by_path`,
`a_patch_reaches_a_math_field`, `a_wrong_shape_is_refused_naming_the_type`,
`world_pos_keeps_full_f64_precision`, `to_value_in_writes_over_any_value`,
`a_registry_resolves_math_types_by_short_name`, `a_vec3_function_is_called_through_values`,
`a_result_slot_receives_the_return`. `euc_reflect/tests/math_alloc.rs` (its own binary, with
`euc_memory::CountingAllocator`): `to_value_in_reuses_a_matching_value`,
`a_vec3_call_with_a_result_slot_allocates_nothing`. `euc_script/tests/reflected_calls.rs`:
`vec3_maps_to_the_vec3_pin`, `a_vec3_function_runs_in_a_graph`,
`a_quat_parameter_is_refused_naming_its_type` (this and `vec3_maps_to_the_vec3_pin` were removed by SCRIPT-20, #819, when it added the pins they refused), `a_saved_graph_with_vec3_defaults_round_trips`
(RON bytes equal after a second save, every float's bits equal, the same results).
`euc_script/tests/reflected_alloc.rs`: `a_reflected_vec3_call_allocates_nothing`. The macro's
`call_generates_a_thunk_and_only_call_does` checks the thunk passes the result slot.

**Settings.** None.

**Done when.** From `engine/`: `cargo test -p euc_reflect -p euc_reflect_macros -p euc_script`,
`cargo run -p xtask -- check-deps`, `check-plan`, and `cargo run -p xtask -- ci`.

**Review.** No math type's in-memory layout changes; no `euc_math` change at all. The REFL-17
call path without a result slot returns what it did. Number calls still allocate nothing;
`Vec3` calls allocate nothing once warm. Graph files are unchanged in format: a `Vec3` default is
still `Literal::Vec3` written by `ron`, whose float text is Rust's shortest round-trip form.

**Built (review).** As above. `euc_reflect/src/math.rs` holds the impls (a `macro_rules!` for
the six types whose reflected fields are their own, and `WorldPos` by hand); `Reflect` gains
`to_value_in`; `src/call.rs` gains `CallFrame::with_result`, the hidden `ResultPart` in
`CallParts` and `__ret_unit`, and `__ret`, `__ret_result` and `__ret_result_unit` take the slot;
`__write_back` writes through `to_value_in`. `euc_reflect_macros`' thunk destructures `result`
from `__parts` and hands it to the return helpers. `euc_script`'s `Conv::Vec3` maps
`euc_math::Vec3` to `PinType::Vec3`; `ReflectedFn::call` writes arguments over the values its
buffer already holds (`resize`, not `clear` and `push`) and reads the result from
`Scratch::reflect_ret`. A mutation check (clearing the argument buffer each call) makes
`a_reflected_vec3_call_allocates_nothing` fail, so the test sees the reuse. No `euc_math` file
changed, and no graph file format changed. Provisional on: REFL-07, REFL-17 and SCRIPT-18
(review).

Choices and why:
- **The impls live in `euc_reflect`, which depends on `euc_math`.** Both module specs already
  say so (reflection: Depends on math, "Crates that cannot depend on us"; math: Depends on none,
  its `Reflect` impls in reflection), and diagnostics' `math.*` cvars follow the same rule
  (DIAG-D10). The other direction would give math its first dependency. A plain dependency, not
  a feature: math has no dependencies of its own, every crate that reflects a component with a
  vector needs it, and a feature would only make the impls depend on feature unification.
- **Structs with named fields, as the derive would write them.** Agents read
  `{"x": 1.0, "y": 2.0, "z": 3.0}`, an editor patch names `/translation/x`, the schema lists
  the fields, and `to_value` is what `#[derive(Reflect)]` on the same struct would produce, so
  nothing changes if math ever derives. The RON tuple text form the math spec names is a graph
  literal's (`Literal::Vec3`, unchanged), not a reflected `Value`'s, which has no RON form of its
  own.
- **Paths pinned to `euc_math::<Name>`** rather than one-segment leaf paths like `Entity`'s:
  `Vec3` is a common name a game may reuse, and the short name still resolves while only one
  type has it (`resolve_name`).
- **`WorldPos` as `{ x, y, z }` in `f64`**, not a newtype holding a `DVec3`: what a position is
  matters to its readers, not its Rust layout, and every field keeps full `f64` precision
  (binary and JSON hold the bits; no float is formatted to text on this path).
- **Zero allocation by reuse, not by a new `Value` variant.** A `Value::Struct` costs a name,
  a field list and field names. A dedicated inline variant (`Value::Vec3`) would give the same
  data two forms that equality, patches, migrations and every codec would have to reconcile.
  Instead `to_value_in` writes over a value of the same shape in place, and a call can be given
  a result slot; the interpreter keeps both its argument values and its result slot between
  calls. A caller that does not use the slot sees `FnInfo::call` return its `Value` as before.
- **Only `Vec3` gets a pin.** The scripting spec says pin types come from reflection but lists
  none, and the graph's set is `Exec`, `Bool`, `Int`, `Float`, `Vec3`, `Entity`. A rotation or
  transform pin grows the graph format, the debugger protocol and the node set, so it is its own
  WP (SCRIPT-20), not a side effect of this one. Until then such a function is refused when
  added, naming the type.

Still open:
- Rotation, transform, `Vec2`/`Vec4` and world-position pins: SCRIPT-20 (filed).
- `Mat3`, `Mat4`, `Vec3A`, `Aabb`, `DAabb`, `Sphere`, `Plane` and the quantised wire types are
  not reflected; each is the same macro line when something needs it.
- The math spec's editor display hints (Euler degrees for quaternions, colour pickers for a
  `Vec4` tagged as colour) need `EditorHint` kinds that do not exist yet (studio inspector work).
- An `Entity` argument still allocates its text id per call, and `Option<Entity>` its variant
  name (SCRIPT-18's note).
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The `eucalyptus` MCP server did not connect in this container, so the board was not updated.
- Architect approval of the `layers.ron` edge `("euc_reflect", "euc_math")` (:275) for `26a296a5`: given (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/batch33-ruling.md Q3
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect approval above. The new edge `("euc_reflect", "euc_math")` in `engine/layers.ron` (protected).
  Both module specs name it; it adds no third-party crate and `euc_math` depends on nothing.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch33-ruling.md P8. The public API this adds: `Reflect::to_value_in` (a provided method on the
  core trait), `CallFrame::with_result` and its meaning (the result goes to the slot and `call`
  returns `Value::Unit`), and the reflected shape and paths of the seven math types, which
  saves, agents and patches will depend on.
- Person check (delegated, Decision Maker, 2026-11-29): accepted, reviews/done-sweep/batch33-ruling.md P8. The hidden thunk helpers changed shape (`CallParts::result`, `__ret*` take the
  slot, `__ret_unit`), so code generated by an older `euc_reflect_macros` does not build against
  this `euc_reflect`; both are workspace crates released together.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 10, with `reviews/done-sweep/retro-b33-prs.md`; the `layers.ron` edge approved (Q3); its checks decided (P8); D4; record `reviews/done-sweep/REFL-19.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### REFL-20 `LocKey` in text formats, and a key-format migration path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REFL-06 | done |

**Goal.** Filed by the REFL-06 done ruling (`reviews/done-sweep/batch40-ruling-b.md` B2, F1). The
module spec says a `LocKey` reflects as its id string in text formats. Since REFL-06 it is a
number in RON and JSON, and the permanent key format (FNV-1a 64, approved in B2) fixes the stored
form as that `u64`. A `LocKey` holds no format version, and rehashing needs the original id,
which a save does not store.

**Scope.** Either text formats write the id beside or instead of the number, through a reverse
table at save time built from every known id (what the `loc-keys` scan builds), or a person
amends the spec to the number form. The reverse table is also the migration story for any future
key-format change: old keys map through it, and keys whose ids no longer exist cannot be carried
over.

**Done when.** Saved bytes in the binary codec unchanged; `cargo test -p euc_reflect`;
`cargo run -p xtask -- ci`.

**Spec.** [reflection.md](../../modules/core/reflection.md), REFL-06.

**Built.** The first choice: text formats write the id. `LocKey` has its own `Serialize` and
`Deserialize` in place of `#[serde(transparent)]`. In a human-readable format a key is written as its
id string when the thread's reverse table holds it; the table is a `LocKeySet` (what `xtask
loc-keys` builds) installed for a write with `euc_reflect::with_loc_ids`, which nests and restores
the previous table on return or unwind. A key the table lacks, and every key written with no table,
is the number, so no file written today changes. Reading takes a string (hashed with `from_id`) or a
number, with or without a table; a negative or over-64-bit number is an error. Non-human-readable
serde formats get the bare `u64` even with a table installed, and the engine's binary codecs write
`key.0` little-endian as before, so saved bytes are unchanged. `LocKeySet::carry_over(old, rehash)`
is the migration path: the id under an old key, rehashed by a new format's hash, or `None` when the
id is gone. Tests in `tests/loc_key_goldens.rs`:
`text_formats_write_the_id_through_the_reverse_table`, `scopes_nest_and_unwind`,
`binary_formats_keep_the_number` (a serializer that is not human readable) and
`keys_carry_over_to_a_new_format_through_the_table`; `a_key_is_stored_as_its_number` still holds.

Still open:
- No engine save path installs a table yet: the studio and games install one built from their
  string tables and `xtask loc-keys` around their text writes.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 7: MARK; built in #998 (`775df5083`); the reflection human review of `carry_over` (migration code) given in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### REFL-21 Patch writes and `FieldAttr` ranges

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REFL-15 | todo |

**Goal.** Filed by the REFL-15 done ruling (`reviews/done-sweep/batch40-ruling-b.md` B4, F2). The
module spec's item 10 says applying a patch checks `FieldAttr` ranges. Nothing does:
`EditorHint::Range` is only a hint, and REFL-15's Still open leaves it as a design call for the
module owner.

**Scope.** A person decides between refuse, clamp and keep, and this WP builds the decision into
`set_field` and `apply_patch` with an error that names the path.

**Done when.** Saved bytes unchanged; `cargo test -p euc_reflect -p euc_reflect_macros`;
`cargo run -p xtask -- ci`.

Still open:
- Person check: refuse, clamp or keep a value outside a field's range on write.

**Spec.** [reflection.md](../../modules/core/reflection.md) (item 10), REFL-15.

### REFL-22 `xtask codegen`'s schema and cvars steps get their tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REFL-07 | done |

**Goal.** Filed by the SCRIPT-22 done ruling (`reviews/done-sweep/batch48-ruling-a.md` A6).
`cargo run -p xtask -- codegen` exits 1 because its `schema` and `cvars` steps name binaries that
`euc_reflect` does not have (`euc-schema`, `euc-cvar-export`), so the command never passes and a
Done-when can name only one of its steps. Build the two tools, or remove the steps from codegen
until they exist, so `xtask codegen` passes on main.

**Done when.** `cargo run -p xtask -- codegen` exits 0 with porcelain clean after it;
`cargo run -p xtask -- ci`.

**Spec.** [reflection.md](../../modules/core/reflection.md) (codegen).

**Built.** The steps are removed from codegen until their tools exist, the Goal's second choice.
`euc_build::codegen::CODEGEN_STEPS` holds script bindgen alone; the schema and cvar steps moved
unchanged to `PLANNED_STEPS`, whose doc says each goes back at the front of `CODEGEN_STEPS`, in
order, in the change that builds its tool. `schema_step()` returns the planned schema step, so
`xtask schema` still runs it and names the missing `euc-schema` tool. `cargo run -p xtask --
codegen` ran script bindgen (4 files and 3 graphs written under `target/codegen/script`, the
checked-in 3 fresh), printed `codegen ok: 1 steps at <commit>`, exited 0, and `git status
--porcelain` listed only this change's files. Test:
`codegen::tests::steps_run_in_the_spec_order_and_name_their_owner` pins both lists.

Still open:
- The tools are not built. A binary in `euc_reflect` would export only the types linked into it
  (its own and the math types), not the engine's registry, so where the schema and cvar export
  tools live, and which registry they read, is a design question for the reflection owner. Filed as REFL-23 (sweep-all-b-ruling row 8).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 8: MARK WITH FILING (REFL-23, the schema and cvar export tools and `xtask schema`); built in #962 (`64c7ba2b7`); on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### REFL-23 The schema and cvar export tools, and `xtask schema`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-22, REFL-18 | done |

**Goal.** Filed by `reviews/done-sweep/sweep-all-b-ruling.md` row 8 (REFL-22), from REFL-22's and
REFL-18's Still open lists. `xtask codegen` passes since REFL-22 because its schema and cvar steps
wait in `euc_build::codegen::PLANNED_STEPS` for tools that do not exist (`euc-schema`,
`euc-cvar-export`), and `xtask schema` fails naming `euc-schema`. The build-system spec lists
`xtask schema` as what writes `target/schemas/` and what engine-mcp runs, and module spec item 14
asks for a `registry.json` per crate plus a merged one. REFL-18 built the document
(`TypeRegistry::schema_export`); nothing writes it from the engine's registry.

**Read first.** REFL-18's and REFL-22's Built paragraphs; `euc_reflect/src/schema.rs` (`SchemaExport`, the canonical writer); `euc_reflect/src/settings.rs` (`Catalogue`, `Setting`, `Kind`) and `settings/files.rs` (`load_catalogue`); `euc_script_engine_api` (`ADOPTERS`, `engine_registry`, the bindgen binary); `euc_build/src/codegen.rs` (`CODEGEN_STEPS`, `PLANNED_STEPS`); `docs/game-engine/settings.md` (a setting's key is its cvar name).

**Change.** `euc_reflect/src/settings.rs` (`Catalogue::cvar_export`), `schema.rs` (the canonical writer shared in the crate); `euc_script_engine_api` (`crate_registry`, `schema_files`, `bin/euc-schema.rs`, `bin/euc-cvar-export.rs`, the `project-files` feature of `euc_reflect`); `euc_build/src/codegen.rs` (the two steps back at the front of `CODEGEN_STEPS`, owned by `euc_script_engine_api`; `PLANNED_STEPS` goes).

**API.** Where the tools live (proposed for a person, taken under the standing instruction): both in `euc_script_engine_api`, the crate that assembles the engine's registry, as SCRIPT-22 set for bindgen; they read `engine_registry()` and, per crate, each adopter's registration alone. Which registry the cvar export reads: the engine has no `#[cvar]` statics, and every module declares its settings once in `<module>.settings.ron`, whose key is the cvar name (`docs/game-engine/settings.md`), so `euc-cvar-export` writes the settings catalogue. `Catalogue::cvar_export(&self) -> String`: canonical JSON `{format: "euc.reflect.cvar_export", version: 1, cvars: [{name, type, default, range, choices, unit, doc, module, group, scope, restart, live}]}` in key order. `euc_script_engine_api::crate_registry(name) -> Option<TypeRegistry>` and `schema_files() -> Vec<(String, String)>`: `registry.json` (merged) and `<crate>.registry.json` per adopter. `euc-schema --out <dir>`, `euc-cvar-export --out <dir> [--root <repo>]`.

**Steps.**
- Propose where the two tools live and which registry they read, for a person to decide. A
  binary in `euc_reflect` sees only the types linked into it. The pattern SCRIPT-22 set for
  script bindgen (the crate that assembles the engine's registry builds the tool,
  `euc_script_engine_api`) is the expected answer; say if another fits better.
- `euc-schema`: writes REFL-18's `SchemaExport` for the engine registry, and the per-crate and
  merged `registry.json` (item 14), under the step's `--out`.
- `euc-cvar-export`: writes the `#[cvar]` registry (`name`, type, default, range, doc).
- Move the two steps back to the front of `CODEGEN_STEPS` in `PLANNED_STEPS`' order, and update
  `steps_run_in_the_spec_order_and_name_their_owner`.

**Tests.** `euc_script_engine_api/tests/schema_tools.rs`: each tool's output twice gives the same bytes; the merged registry lists every adopter's functions and each crate's file only its own; the cvar export holds `r.gi.method` with its module and choices. `euc_reflect` settings unit test: a small catalogue's cvar export is canonical and in key order. `euc_build`'s `steps_run_in_the_spec_order_and_name_their_owner` names schema, cvars, script-bindgen.

**Settings.** None.

**Done when.** `cargo run -p xtask -- schema` and `cargo run -p xtask -- codegen` exit 0 with
porcelain clean after them, their output named in the Built paragraph; a test that each tool's
output is deterministic (two runs, same bytes); `cargo run -p xtask -- ci`.

**Review.** The tools see the engine's registry, not a game's; a game's own `xtask schema` is not in scope. The cvar export is the settings catalogue, which a person confirms as the cvar registry until a `#[cvar]` exists. Output order is sorted (module rule 2).

**Spec.** [reflection.md](../../modules/core/reflection.md) (item 14, schema export);
[build-system.md](../../modules/build-ops/build-system.md) (codegen driver, schema stamp); REFL-18,
REFL-22.

**Built (review).** Both tools are in `euc_script_engine_api`, the crate that assembles the engine's registry (SCRIPT-22's pattern), taken under the standing instruction to go with the recommended option; a person confirms. `euc-schema --out <dir>` writes REFL-18's `SchemaExport` for `engine_registry()` as `registry.json` and, per adopter, `<crate>.registry.json` from that crate's registration alone (`crate_registry`, `schema_files`). `euc-cvar-export --out <dir> [--root <repo>]` writes `cvars.json` from `Catalogue::cvar_export` (new in `euc_reflect`, format `euc.reflect.cvar_export` version 1): no `#[cvar]` statics exist, and a setting's key is its cvar name (`docs/game-engine/settings.md`), so the settings catalogue is the cvar registry, 945 cvars today; a catalogue problem fails the tool. `CODEGEN_STEPS` is schema, cvars, script-bindgen again; `PLANNED_STEPS` is gone. Output: `cargo run -p xtask -- schema` printed `euc-schema: wrote 3 files to target/codegen/schema` and `schema ok`; `cargo run -p xtask -- codegen` printed `codegen ok: 3 steps` (`target/codegen/schema/`, `target/codegen/cvars/cvars.json`, `target/codegen/script/`); `git status --porcelain` showed nothing but this change after both. The output goes to `target/codegen/<step>/` as the driver already did; the build-system spec's `target/schemas/` is not changed here. Tests: `euc_script_engine_api/tests/schema_tools.rs` (each tool twice, same bytes; the merged registry is the union of the per-crate files; the cvar export holds `r.gi.method` as a choice of `lighting-gi`), `euc_reflect`'s `the_cvar_export_is_canonical_and_in_key_order`, `euc_build`'s updated `steps_run_in_the_spec_order_and_name_their_owner`. Not in scope: the schema hash in the export, a game's own registry.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 8: MARK; built in #1073 (`05d5d4dfc`). `reviews/p4-other-ai-prs-ruling.md` §3: CONFIRM WITH CONDITIONS (the tools in `euc_script_engine_api`, the settings catalogue as the cvar registry). Its conditions are met by this marking: the reflection spec's risk bullet on two declarations of a cvar (an open question for a person) and the build-system spec's schema stamp brought in line with the code. `xtask schema` and `xtask codegen` exit 0 with a clean tree at `2b25b29c7` (`ci-logs/dm/sweep8-refl23-codegen-2b25b29c.log`: 945 cvars), and `schema_tools.rs` passes. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

## Module rules for implementers

1. Decoding untrusted bytes never panics and never allocates without a bound.
2. Registry and schema output order is stable (sorted), so goldens do not churn.
3. Attributes are opaque to this crate; the module that owns a key interprets it.
4. No serde type in a public signature.
