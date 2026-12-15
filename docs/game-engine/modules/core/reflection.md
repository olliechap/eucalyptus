# Reflection (`euc_reflect`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_reflect` (registry, binary and text formats, migrations, cvars, patches, schema export), `euc_reflect_macros` (`#[derive(Reflect)]`, `#[cvar]`, `#[script_api]`) |
| Depends on | [memory](memory.md), [math](math.md) |
| Used by | [ecs](ecs.md), [runtime-kernel](runtime-kernel.md) (cvars; see kernel's interface request), [platform](platform.md) and [diagnostics](diagnostics.md) (cvars, peer L0), every component and asset crate, [ui-runtime](../gameplay/ui-runtime.md), [player-settings](../gameplay/player-settings.md), [narrative-cinematics](../gameplay/narrative-cinematics.md), [input](../gameplay/input.md) and [audio-engine](../audio/audio-engine.md) (`LocKey`), [replication](../networking/replication.md), editor-shell (studio), collaboration (studio), [scripting](../gameplay/scripting.md), [engine-mcp](../ai-tooling/engine-mcp.md) |
| Phase first needed | P1 (v1), editor hints by P2, replication attributes by P3, v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `#[derive(Reflect)]` in `euc_reflect_macros` (named, tuple and unit structs and enums; `skip`, `default`, `rename`, opaque `attr(...)` and typed `hint(...)` field attributes; `Reflect` bounds on type parameters), with `TypeInfo`, `FieldInfo`, `VariantInfo` and `Attr` from REFL-01 and a `TypeRegistry` in path order (ECS-22; name order before). `EditorHint` covers range, step, unit, tooltip, hidden and read-only, and `TypeInfo::json_schema` writes the range as `minimum` and `maximum`. A range may give one end (`range(min = 0)`); the open end is infinite and the schema leaves it out. `u8`, `u16` and `u32` are stored as `I64`; `Vec<T>` is a list, a fixed-size array `[T; N]` a list of exactly `N` items, and `Option<T>` an enum of `Some` and `None`. The older `derive_reflect!` is a deprecated alias. RON, a binary `Value` codec that rejects hostile input (bounded nesting, bounded preallocation), typed cvars (a cvar keeps the type it was first set with), and JSON Schema export built with `serde_json`. `Value` also has `I64`, `F64` and `Enum`. The `patch` module diffs two values into a `Patch` of set, replace, insert and remove operations by `Path`, applies it, inverts it, and converts it to and from a `Value` and JSON; editor transactions store their undo as these patches. `FieldInfo::optional` says whether a field has `#[reflect(default)]`, so a migration knows which new fields load without a value (SCRIPT-02). `FieldInfo::doc` holds the field's doc comment, lines joined by spaces, which agent tool schemas use as the field's description (MCP-01); a type that does not implement `Reflect` where one is needed gets the error "`T` is not a reflected type" with a note to derive it.

**Done (replication attributes, REFL-04, done).** `#[net(k = v, ..)]` on fields (named, tuple and enum variant fields) and `#[replicated(..)]` on types are stored as `net.<k>` and `replicated`/`replicated.<k>` attrs with canonical text values, in one pass in source order alongside `#[reflect(attr(..))]`. `derive(Reflect)` declares only `net`; `#[replicated]` resolves once replication's `derive(Replicated)` declares it (REPL-01), so its end-to-end fixture moves to REPL-02 and the reading is unit-tested in `euc_reflect_macros`. Since NETC-12 the same pass stores netcode's `#[predicted(..)]` on types (`predicted`/`predicted.<k>`, one per type) and `#[predict(..)]` on fields (`predict.<k>`); netcode's `derive(PredictedComponent)` declares both, and keys are checked for duplicates per namespace. Misplaced attributes, empty `#[net()]`, duplicate keys, non-word keys and values outside the grammar are compile errors with spans (`compile_fail` doctests on `euc_reflect::Reflect`); key names and meanings are left to the owners.

**Done (settings files reader, REFL-09).** `settings::files`, behind the non-default `project-files` feature, finds every `<module>.settings.ron` under `docs/game-engine/modules/` (`load_catalogue`), reads and writes saved values in a `config/` folder (`load_values`, `save_value`, `config_dir`) and lists the games (`games`). It is for tools: a packaged game has no `docs/` folder. `euc_knowledge` re-exports it under its old paths and keeps the project check, which needs the module specs.

**Done (type paths, ECS-22, done).** `TypeInfo::path` is a type's one stable name: `derive(Reflect)` writes `concat!(module_path!(), "::", <unraw ident>)`, or the `#[reflect(path = "...")]` pin, and emits the doc-hidden `__derive::TypePath` from the same tokens, which `derive(Replicated)` uses for `NAME`. A pin goes on the type, once, with two or more `::`-separated ASCII identifier segments without `r#`, the last equal to the unraw ident; each broken rule is its own compile error. `TypeInfo::leaf` sets `path = name`, so hand-written impls (`Entity`, `EntityGuid`, primitives, containers) keep one-segment paths; `short_name()` is the path's last segment, and `name` keeps the source text (`r#loop`). `TypeInfo`, `FieldInfo` and `VariantInfo` are `#[non_exhaustive]`, built with `TypeInfo::leaf`, `FieldInfo::new` and `VariantInfo::new` and `const fn with_*` builders; `Attr` stays exhaustive. `resolve_name` is the one name rule (an exact path, else the paths whose short name it is: one answers, more is `NameError::Ambiguous` with the candidates sorted, none is `Unknown`). `TypeRegistry` is keyed by path: `get` is exact, `resolve` follows `resolve_name`, and `iter` runs in path order.

**Done (session values, REFL-10, done).** `settings::SessionValues` holds a running session's values for `Session` settings, checked against the catalogue (the key exists, its scope is `Session`, it is live, the value fits its kind), with `restart` settings fixed once the session opens, layered last over the resolved values as `Source::Session`, and never written to a file. The catalogue check no longer refuses a live `Session` setting; like any live setting it needs a crate that names it.

**Done (versions and migrations, REFL-05, done).** `TypeInfo::version` (1 by default) from `#[reflect(version = N)]`. A `Migration` is one step of a type's history, from version N to N+1 on a `Value`; a `MigrationSet`, owned by whoever loads data, runs the chain from the stored version to the current one. A gap is `ReflectError::MissingMigration` and a stored version above the build's is `FutureVersion`; nothing is skipped. `MigrationSet::check` reports every registered type above version 1 that lacks a step, and every step that names an unregistered type or a version not yet reached. `encode_versioned` and `decode_versioned` are the persistent form: magic `MERV`, a sorted table of the versions of the root type and of every versioned type nested in its fields, then the value's binary encoding; decoding migrates the root and then each nested type, and never panics on any bytes. A nested type is found by identity: the derive records each field's type (`FieldInfo::field_type`), so a field written with a module path or an alias, or one whose short name another registered type shares, is still found, in structs and tuple structs alike. Such a type must be registered, and one that is not is an error when writing and when loading; so is a derived field whose type names a generic parameter of its holder, which the derive cannot record. A field described by hand gives its type with `FieldInfo::with_type_info`, or is matched to the registered paths by whole trailing path segments (`locks::Lock` finds `game::locks::Lock`, `other::Lock` does not), and more than one match is an error. On load, a type the file lists at another version than the build's, for which the walk found no value to migrate, fails the load, unless a step that ran names the type in `Migration::drops`. A step that creates a nested value says which version it wrote (`Migration::writes`); that version applies to the fields the chain added and everything inside them, and a field that was there before keeps the file's version. `Migration` is `#[non_exhaustive]` and built with `Migration::new`. This wraps the existing named-field encoding rather than the MERF form sketched below, and has no process-wide registration. REFL-14 extends the walks to containers and enum payloads (below).

**Done (the versioned walk reaches containers and enum payloads, REFL-14).** `TypeInfo` names a list's or an option's element type (`TypeInfo::element`, `with_element`, `element_type`): `Vec<T>`, `[T; N]` and `Option<T>` each describe themselves per `T`. Both versioned walks follow every field of a struct, tuple struct or enum variant and the elements of lists and options to any depth; structs, tuple structs and enums are listed and migrated wherever they sit, and an enum's payload is walked against the variant the value holds. The header is format 2: each listed type also records how many values of it the body holds. On load, the values of a type listed below the build's version that the file held are counted, and a shortfall fails the load unless a step that ran names the type in `drops`, so drops are judged per value; a type with no values needs no drop. A step names the fields it wrote whole with `Migration::writes_fields` (field, then the versions of the types inside it), which covers a value replaced in place under an existing name; in a format 2 file a value no step names, of a type the file does not list and above version 1, fails the load. Format 1 files, everything written before, still load under REFL-05's rules, now with their container and variant values migrated too. `TypeRegistry::register_nested::<T>()` registers `T` and every struct, tuple struct and enum reachable from it. `MigrationSet::check` also reports `writes` naming unregistered types or versions a type has not reached. Maps are not walked: no `Reflect` impl for a map exists yet.

**Built (copies that outlive their code, SCRIPT-17, done).** `detached(info)` returns a copy of a type description that holds nothing of the code that described it: every type it reaches through fields, variants and its element is copied too, with each name, attribute, hint and doc on the heap, and a type that holds itself through a container names its own copy. A field's type (`FieldInfo::type_info`) and a container's element (`TypeInfo::element`) are a `TypeRef`, which is the type's `Reflect::type_info` as the derive records it or a copy's (`TypeRef::of`, `TypeRef::to`, `TypeRef::get`); `field_type` and `element_type` read them as before. Copies are kept until the process exits, one per distinct description. The world registers its reflected types through it, so a plugin library's descriptions outlive the library (scripting spec). The world calls the `detached` of the `euc_ecs` that made it, through a pointer `World::new` stores, so a plugin library's registrations share the host's copies across reloads (SCRIPT-23, done).

**Done (`LocKey` hashes and the collision check, REFL-06).** `LocKey::from_id` is a written contract: 64-bit FNV-1a over the id's UTF-8 bytes as given, offset basis `0xcbf29ce484222325` (`LocKey::OFFSET_BASIS`), prime `0x100000001b3` (`LocKey::PRIME`), no seed, the same on every target and in `const` items; goldens pin the FNV reference vectors, the engine's own ids, a key's stored form and a real colliding pair (`c.8d3411ac41b40c8c` and `c.521763bcf76ced5a`). The hash is the one saves already held, so no bytes changed. `LocKey::check_id` is the id grammar (`a-z0-9_-` segments joined by `.`, at most 128 bytes); `LocKeySet` holds ids by key and returns a `LocKeyCollision` naming both ids and where each was seen. `settings::setting_name_id`, `setting_help_id`, `setting_option_id` and `Setting::loc_ids` build the settings menu's ids for the menu and the check alike. `euc_knowledge::loc_ids` scans Rust sources (literals passed to `LocKey::from_id` and `TextSource::key`), string tables under `strings/` folders and the settings catalogue; `xtask loc-keys` runs it (and lists ids with `--list`, or adds a game's folders with `--rust` and `--strings`), and `check-deps`, which `ci` runs, fails on a collision or a bad id. Ids reached only through variables are checked once a string table names them.

**Built (`LocKey` in text formats, REFL-20, done).** A `LocKey` is written as its id string in human-readable formats (RON, JSON) when a reverse table holds the id: a `LocKeySet` of every known id, installed for a write with `with_loc_ids`, scoped to the thread and restored on return or unwind. A key the table does not hold, and every key written with no table installed, stays a number, so nothing written today changes; reading takes either form (a string is hashed with `from_id`). Non-human-readable serde formats get the bare `u64`, and the binary codecs write `key.0` little-endian as before. `LocKeySet::carry_over` maps an old key through the table to its id and rehashes it with a new format, the migration path for any future key-format change; a key whose id is gone cannot be carried over. Nothing in the engine installs a table yet: the studio's and the games' save paths do, from the ids `xtask loc-keys` and their string tables name.

**Done (bounded binary reads, REFL-13, done).** `from_binary` caps what a list or struct reserves before it reads its items at 1,024, so the reservations of all open levels stay a small multiple of the input, however many items a damaged input declares.

**Done (duplicate reflected names, REFL-12, done).** The derive refuses two fields, or two variants, that reflect under the same name, so a rename can no longer make one shadow another in `to_value` and `from_value`.

**Done (object-safe `Reflect`, REFL-11, done).** `Reflect: ReflectAny + Send + Sync` is object safe: a `&dyn Reflect` or `Box<dyn Reflect>` of a live value reports its `TypeInfo` (`reflect_type`), name and `Value`, and downcasts (`is`, `downcast_ref`, `downcast_mut`). `ReflectAny` (`reflect_type`, `as_any`, `as_any_mut`, `as_reflect`) has one blanket impl for every `Reflect` type. Construction is `FromReflect::from_value`, which `derive(Reflect)` and every hand-written impl implement. No saved byte changed.

**Done (field access and patches through `&dyn Reflect`, REFL-15).** `get_field`, `get_field_mut`, `set_field`, `apply_patch` and `as_value` are provided methods of `Reflect`, built on hooks the derive, the primitives and the containers implement (`reflect_field`, `reflect_element`, their `_mut` forms, and `set_value`). Paths are `Patch` paths: they pass through an enum or an `Option` to what it holds, and an index step on a struct names a tuple field. `set_value` builds the new value first and then writes reflected fields in place, so a refused value changes nothing and skipped fields keep their values at every depth; a hand-written leaf without `set_value` is written through its holder. `apply_patch` applies the ops to the `Value` of the deepest value they share and writes that back: all or nothing, deterministic, equal to `Patch::apply` on the whole value. Errors are `ReflectError::Field(FieldError)` naming the path. `as_value` is `to_value` counted in `value_encodes()`. The `Reflect` impls of `Vec<T>`, `[T; N]`, `Option<T>` and derived generic types bound `T: FromReflect`. Ranges are not checked on write.

**Built (`#[script_api]` and function reflection, REFL-07, done).** `#[script_api(stability, since, path, attr(..))]` (in `euc_reflect_macros`, re-exported as `euc_reflect::script_api`) on a public free function adds a hidden `static` `FnInfo` beside it, which `fn_info!(path::name)` names; on an inherent `impl` block it records every `pub fn` (a method's own `#[script_api(..)]` overrides the block's keys, `skip` leaves one out) as `ScriptMethods::SCRIPT_METHODS`. An `FnInfo` holds the name, module, an optional path pin, the owner type and receiver for a method, each parameter's name, passing (`Value`, `Ref`, `Mut`) and reflected type (`&str` as `String` by `Ref`), the return type, `stability` (`experimental` unless given; `stable` needs `since`) and `since` stored as `Attr`s ahead of the `attr(..)`s, the doc comment and Rust's `#[deprecated]`. `FnInfo::path` is the pin, else the owner type's reflected path or the module, then the name; `FnId` is FNV-1a 64 of it with `LocKey`'s constants; `signature()` is canonical text from type paths. `TypeRegistry::register_fn` and `register_methods` list functions by path in a `BTreeMap`, keep one entry for the same function twice, refuse a different function at a registered path and two paths with one id, and register the structs and enums the owner, parameters and return reach; `functions`, `function`, `function_by_id` and `resolve_function` read them. Generic, `async`, `unsafe` and `extern` functions, pattern parameters, slices, `impl Trait`, reference and `Result` returns, trait impls and unreflected types are compile errors naming the function and the parameter. Nothing runs or registers before `main`.

**Built (calling a reflected function through `Value`, REFL-17, done).** `#[script_api(call)]` on a function or a block also generates a thunk behind `FnInfo::call(&mut CallFrame) -> Result<Value, ReflectError>`: it checks the receiver (downcast from `&mut dyn Reflect` or `&dyn Reflect`; a `self` receiver is rebuilt from its value), the argument count, and every host context parameter, builds each argument with `FromReflect`, calls the function once, writes `&mut T` arguments back into the frame's values and returns the result's `Value`; any failure before the call leaves the function unrun. `#[script_api(context)]` on a `&T` or `&mut T` parameter makes it a host context parameter: recorded in `FnInfo::context`, left out of `params` and `signature()`, and found by `TypeId` among the frame's `ContextSlot`s, which lend any `'static` value (an ECS `World`, a resource) without reflection naming it. `Result<T, E>` returns are allowed (REFL-07's refusal is gone): `FnInfo::fallible`, `ret` is `T`, `signature()` ends `-> Result<T>`, and through a call an `Err` (`E: Display`) is `CallError::Failed`. Errors are `ReflectError::Call(CallError)` naming the function and the parameter. A call with number arguments allocates nothing. Functions without `call` generate nothing more. Since SCRIPT-06 (done) each `ContextInfo` also records its `position` among the function's parameters as written (receiver aside), so generated code (the graph Rust back end) can call the function itself with its context parameters in their places.

**Done (`#[script_api]` on types, resources and events, REFL-16).** `#[script_api(stability, since, attr(..), component | resource | event)]` on a public, non-generic struct or enum that derives `Reflect` implements `ScriptType`, whose `SCRIPT_TYPE` is a `'static` `ScriptTypeInfo`: the type's `type_info`, a `ScriptTypeKind` (`Value` unless `component`, `resource` or `event` is given), `stability` (`experimental` unless given; `stable` needs `since`) and `since` stored as `Attr`s ahead of the `attr(..)`s, the doc comment and Rust's `#[deprecated]`. It reads only the item's own tokens and the derive reads nothing of it, so it works above or below `#[derive(Reflect)]`, and the derive declares no `script_api` helper; the type's `TypeInfo` is unchanged. A type without `Reflect` fails `ScriptType`'s supertrait bound; a private, generic or union type, two kinds, `path`, `call` and `skip` on a type, and a kind on a function are compile errors naming the item. `TypeRegistry::register_script_type` (and `register_script_info`) lists script types by path in a `BTreeMap`, registers the type and what it reaches, keeps one entry for the same info twice, refuses a different info at a registered path and two paths with one `ScriptTypeId` (FNV-1a 64 of the path, `FnId`'s contract); `script_types`, `script_types_of`, `script_type`, `script_type_by_id` and `resolve_script_type` read them. Reflection does not check a kind against the ECS's `Component`, `Resource` and `Event` traits.

**Done (functions and script types in the schema export, REFL-18, done).** `TypeRegistry::schema_export()` returns a `SchemaExport` whose `to_json()` writes one canonical JSON document (keys sorted, two-space indents, trailing newline; format `euc.reflect.schema_export`, `version` 1): `types`, every registered type and every struct, tuple struct and enum a listed type, script type or function reaches, each with a JSON Schema 2020-12 at `$id` `euc://schema/<path>/<version>` (structs as closed objects with hints as `minimum`, `maximum`, `x-euc-unit`, `x-euc-step`, `x-euc-hidden`, `readOnly` and the doc as `description`; enums as `oneOf` `{variant, payload}`, as agent JSON writes them); `script_types` (path, hex id, kind, stability, since, attrs, doc, deprecation, schema); and `functions` (path, hex id, name, owner, receiver, signature, parameters with their types' schemas, return, fallible, callable, host context parameters, stability, since, attrs, doc, deprecation), each in path order. Named types appear once and are `$ref`ed elsewhere. A golden pins the bytes. `TypeInfo::json_schema` is unchanged. The engine-mcp tool or resource that serves the document is MCP-35.

**Built (math types, REFL-19, done).** `euc_reflect` depends on `euc_math` and implements `Reflect` and `FromReflect` for `Vec2`, `Vec3`, `Vec4`, `Quat` (`x`, `y`, `z`, `w`), `DVec3`, `WorldPos` and `Transform` (`translation`, `rotation`, `scale`) in `src/math.rs`: each is a `TypeKind::Struct` with named fields whose `FieldInfo`s record their types, a `Value::Struct` named by its short name, read and written by field path and patched in place, with its path pinned to `euc_math::<Name>`. `WorldPos` reflects as `{ x, y, z }` in `f64`, not as a newtype. `Reflect::to_value_in(&self, &mut Value)` is a new hook (default `*out = self.to_value()`); the math types override it, so writing one over a value of its own shape changes only the numbers. `CallFrame::with_result(&mut Value)` gives a call a result slot: the thunk writes the result there through `to_value_in` and returns `Value::Unit`, and `&mut T` write-backs use `to_value_in` too, so a `Vec3` call through reused values allocates nothing. `Mat3`, `Mat4`, `Vec3A`, `Aabb`, `DAabb`, the quantised types and the editor display hints (Euler degrees, colour) are not reflected yet.

**Built (script API registration, SCRIPT-22, done).** `ScriptApiError` (`Function(FnRegisterError)` or `Type(ScriptTypeError)`, `From` both) is what a crate's `register_script_api` returns. The call thunk `#[script_api(call)]` generates allows `deprecated`, so marking a `#[deprecated]` function no longer warns in its own crate (`tests/deprecated_call.rs` denies the lint).

**Done (narrow signed integers, VOX-08b).** `i8` and `i16` implement `Reflect` and `FromReflect` as primitives (`TypeKind::Primitive`, one-segment paths), stored as `Value::I32`, which holds every value they take; either integer value reads back when it is in range and is refused out of it, as the unsigned integers are. Added for `euc_voxel_data`'s `EditOp::Raise(i16)`, so the edit types derive `Reflect`. No existing type's value, binary form or schema changes.

**Done (`xtask codegen` passes without the reflection tools, REFL-22, done).** The codegen driver's schema and cvar export steps named tools this crate does not have (`euc-schema`, `euc-cvar-export`), so `cargo run -p xtask -- codegen` always exited 1. The two steps moved from `euc_build::codegen::CODEGEN_STEPS` to `PLANNED_STEPS`, so `xtask codegen` runs script bindgen alone, writes its stamp and exits 0, leaving the tree clean; `xtask schema` still runs the planned schema step and names the missing tool. Each step goes back at the front of `CODEGEN_STEPS` in the change that builds its tool. The tools are not built: a tool inside `euc_reflect` would see only the types linked into it, so where the whole engine's registry is assembled for them is open.

**Done (the schema and cvar export tools, REFL-23, done).** `cargo run -p xtask -- schema` runs `euc-schema`, which writes REFL-18's export for the engine registry into `target/codegen/schema/`: `registry.json` merged, and `<crate>.registry.json` for each crate that registers script API items (item 14). `xtask codegen` runs it, then `euc-cvar-export`, which writes `target/codegen/cvars/cvars.json` (`Catalogue::cvar_export`: name, type, default, range, choices, unit, doc, module, group, scope, restart and live, in name order), then script bindgen. Both tools are in `euc_script_engine_api`, the crate that assembles the engine's registry, as SCRIPT-22 set for bindgen. The engine has no `#[cvar]` statics; every module declares its settings once and a setting's key is its cvar name, so the cvar export reads the settings catalogue until `#[cvar]` exists. Both outputs are canonical and sorted: two runs give the same bytes.

**Still to do.** Map `TypeInfo` names neither key nor value type (there is no map impl yet). The sketch's `TypeInfo` (version, schema hash, field ids, nested kinds) and the global sealed registry, migrations, the schema hash in the export, and the rest of this spec.


## Purpose and scope

`euc_reflect` is the single description of every component, asset, cvar and command payload.
Editor inspectors, undo, save games, JSON Schema for agents, and the fallback serializer all
read `TypeInfo` instead of a second hand-written schema. Replication and the asset pipeline
may generate faster code, but the metadata they trust is produced here.

The crate depends only on memory and math. It does not depend on the kernel, ECS, or any
higher layer. Crates that cannot depend on us (math, memory) get their `Reflect` impls and,
for math, their cvars written in this crate. Memory's cvars are mirrored by
[diagnostics](diagnostics.md), not here, because that is what the memory doc specifies.

**In scope**

- `Reflect` and `#[derive(Reflect)]`: fields, variants, generics that monomorphise to concrete types.
- `TypeRegistry` and `TypeInfo`, sealed after startup, including a hot-reload re-seal.
- `FieldAttr`: range, unit, editor hint, default. Foreign attributes (`#[replicated]`, `#[net]`) stored opaquely so [replication](../networking/replication.md) can read them.
- Binary serializer (fast path) and text adapters (RON and JSON).
- `Migration` between type versions.
- `CVar<T>` and `#[cvar]`.
- `Patch` (typed diff) for undo, collaboration and agent edits.
- `SchemaExport`: JSON Schema draft 2020-12 with stable `$id`s.
- `LocKey(u64)` and its `const` hash, so any crate can store a localisation key without depending on UI.
- `#[script_api(stability, since)]` and reflection of free functions (`FnInfo`), so any crate can expose items to scripts without depending on `euc_script`.

**Out of scope (owned elsewhere)**

- ECS columns, entities, schedules: [ecs](ecs.md) maps `ComponentId` to `TypeInfo`.
- The inspector widget, undo stack and command palette: editor-shell (studio) applies `Patch`.
- The replication protocol, interest, and `#[replicated]` / `#[rpc]` macros: [replication](../networking/replication.md). We store the attributes; we do not decide what is sent.
- Bit-packing layouts (`QuantizedQuat` and friends): [math](math.md) and [transport](../networking/transport.md). We name the types.
- Asset cooking: [asset-pipeline](../assets/asset-pipeline.md) calls the serializer.
- MCP transport and permission checks: [engine-mcp](../ai-tooling/engine-mcp.md) serves `SchemaExport`.
- String tables, MessageFormat, locale switching and lookup: [ui-runtime](../gameplay/ui-runtime.md). We define only the key.
- Script bindgen (WIT, node descriptors, host shims) and the script runtime: [scripting](../gameplay/scripting.md) reads the registry.

## What to build

1. **`Reflect`**: object-safe trait with `type_info()`, `get_field`, `set_field`, `as_value`, `apply_patch`. Implemented for primitives, `String`, `Vec<T>`, `Option<T>`, fixed arrays, and every [math](math.md) type in this crate.
2. **Derive**: `#[derive(Reflect)]` emits a `'static` `TypeInfo` and a registration function. Compile errors name the field. `#[reflect(skip)]` excludes a field from all formats. The type's path is `module_path!()::Ident` or its `#[reflect(path = "...")]` pin (ECS-22; rules under "Type paths").
3. **`TypeRegistry`**: process-wide map from stable type name (`euc_physics::RigidBody`), the `TypeInfo::path`, to `TypeInfo`. `seal()` after plugin startup makes reads lock-free. Hot reload builds a new registry, runs migrations, then swaps.
4. **`TypeInfo`**: struct, tuple struct, enum, list, map, primitive, opaque. Each field has a stable `field_id: u16` assigned by declaration order in v1 and never reused after removal (the id is stored in the derive, not recomputed from the live order).
5. **`FieldAttr`**: `range`, `unit` (`"m"`, `"s"`, `"rad"`, `"kg"`), `EditorHint` (slider, colour, euler degrees, asset picker, multiline), default literal. Unknown attributes are kept as `Attr { name, value }` so `#[replicated(...)]` and `#[net(...)]` round-trip without this crate parsing them.

   > **Resolution (delegated review, 2026-10-29, REFL-04; project review record
   > `reviews/refl04-replication-attrs-decision.md`):** Foreign attributes are stored as
   > `Attr { key, value: Option<&'static str> }` in `TypeInfo::attrs` and `FieldInfo::attrs` (the
   > built names; the sketch's `FieldAttr::extra` and `Attr { name, value }` are superseded). A
   > type's `#[replicated(k = v, ..)]` becomes `replicated` (marker, no value) followed by
   > `replicated.<k>` entries. A field's `#[net(k = v, ..)]` becomes `net.<k>` entries. Entries keep
   > source order. Values are canonical text in the attribute value grammar below. `derive(Reflect)`
   > declares `net` as a helper. It reads `replicated` but does not declare it: replication's
   > `derive(Replicated)` does, so `#[replicated]` without that derive is a compile error. The derive
   > rejects misplaced attributes, empty `#[net()]` and `#[replicated()]`, duplicate keys, non-word
   > keys and values outside the grammar. `replicated` and `net` are reserved: a
   > `#[reflect(attr(..))]` key cannot take either name. It never checks key names or meanings.
6. **Binary format (`MERF`)**: little-endian, packed, versioned, prefixed by the type's schema hash. POD structs marked `#[reflect(plain)]` memcpy. Others write a presence bitset keyed by `field_id`.
7. **Text adapters**: RON for assets and golden files (diff-friendly), JSON for agents and MCP. Both go through `Value`, not through a second derive. `Serializer` and `Deserializer` are the traits those adapters implement.
8. **`Migration`**: a function from version N to N+1 on `Value`. Loading version N applies the chain up to current. A missing step is a hard error. Adding a field with a default needs no migration; removing or renaming does.
9. **`CVar<T>`**: typed, ranged, with a restart flag. `#[cvar(name = "kernel.tick_rate", default = 120)]` on a static. Math cvars (`math.strict`, `math.assert_fp_env`) are registered by hand in this crate and call `det::set_strict` / the assert flag. Memory cvars are not registered here.
10. **`Patch`**: a list of ops (`Set`, `Insert`, `Remove`, `Replace`) addressed by field id or list index. `diff(a, b)` and `apply`. Inverse patches for undo. Apply validates against `FieldAttr` ranges and returns `ReflectError` on a bad value; it does not panic.
11. **`SchemaExport`**: JSON Schema 2020-12. `$id` is `euc://schema/<type_name>/<version>`. Numeric fields emit `minimum`/`maximum` from `range` and `x-euc-unit` from `unit`. Editor hints are `x-euc-hint`. This is the contract [engine-mcp](../ai-tooling/engine-mcp.md) asked for.
12. **`Value`**: a owned JSON-like tree (`Null`, `Bool`, `I64`, `U64`, `F64`, `String`, `Array`, `Map`, `Enum { variant, payload }`) used by migrations, patches and the agent surface. Not used on the replication hot path.
13. **Schema hash**: blake3 (first 8 bytes) of the canonical type description (name, version, field ids, field type names, attr names). ECS snapshots and replication already store a hash; both should use this one.
14. **Registry dump**: `registry.json` emitted by `xtask schema` and served to agents. One file per crate plus a merged file.
15. **Opaque handles**: `Entity`, `AssetId`, `AssetRef<T>` reflect as strings or `u128` newtypes with an `x-euc-hint` of `entity` or `asset`, not as the pointed-to object.
16. **Agent commands**: list types, export one schema, diff two values, validate a patch. Listed in Agent surface.
17. **`LocKey`**: `LocKey(u64)` with `const fn from_id(&str)`, a 64-bit FNV-1a hash of the namespaced string id (`"hud.ammo.count"`); the contract (offset basis, prime, input bytes, no seed) is in `euc_reflect/src/loc.rs`. Reflects as the id string in text formats. `xtask loc-keys` lists every key seen, and the build fails on a collision. [ui-runtime](../gameplay/ui-runtime.md) re-exports it and owns tables and lookup.
18. **`#[script_api]` and function reflection**: the attribute (in `euc_reflect_macros`) marks types, functions, resources and events with `stability` and `since`, stored as `Attr`s. Free functions get an `FnInfo` (name, parameter and return `TypeInfo`s, attrs) registered like types. [scripting](../gameplay/scripting.md)'s bindgen reads both; this crate does not generate bindings.

## How it works

### Type paths

ECS-22 (`reviews/ecs22-expansion-review.md`). A type's path is its one stable name: the world,
snapshots, replication and the agent tools key a reflected type by it.

- **Default:** `concat!(module_path!(), "::", <unraw ident>)`. A raw module segment keeps the `r#`
  that `module_path!` writes; the type's own segment is unraw (`my_game::loop` for `r#loop`).
- **Pin:** `#[reflect(path = "...")]` on the type, at most once: two or more `::`-separated ASCII
  identifier segments without `r#`, the last equal to the unraw ident. Anything else is a compile
  error saying which rule failed.
- **What the default follows:** the crate name Cargo passes (the lib target name, `-` as `_`), the
  module names and their nesting.
- **What it does not follow:** rustc version, edition, target, profile, crate type (a cdylib in
  development and a static library in shipping give the same paths), `#[path]`, file layout,
  re-exports and a dependent's `package =` rename.
- **What moves it:** renaming the crate or the lib target, renaming or moving a module, and moving
  the type to another crate. A hot swap whose type moved module drops its column through
  `restore_ron_known`'s skipped list unless the type pins its path.
- **Surprises:** a type declared in a function body takes its module's path, without the function;
  every instantiation of a generic type shares one path; an integration test's crate name is its
  file stem.
- **Lookups:** an exact path first, else the short name (the path's last segment) when exactly one
  registered type has it. An ambiguous short name is refused naming the candidates, everywhere.
- **Engine types:** an engine type pins `#[reflect(path = "euc_<crate>::<Type>")]` in the WP that
  first makes it a reflected component, a replicated type or persisted. None is yet. The
  persistent-format WPs decide whether to refuse unpinned types.

### Registration and seal

```mermaid
flowchart TD
    D["#[derive(Reflect)] + #[cvar]"] --> REG[inventory of registration fns]
    BOOT[plugin startup] --> REG
    REG --> TR[TypeRegistry unsealed]
    MATH[hand-written math Reflect + math.* cvars] --> TR
    TR --> SEAL[seal: freeze, build schema hashes]
    SEAL --> READ[lock-free reads: serialize, schema, inspector]
    HOT[hot reload of a dylib] --> NEXT[build next registry]
    NEXT --> MIG[migrate open Values and cvars]
    MIG --> SWAP[swap Arc, drop old]
```

Registration uses a distributed slice (`inventory` or `linkme`; see Open-source starting points).
Order is sorted by type name before seal so the registry dump is deterministic. After `seal()`,
field lookup is a binary search on `field_id` inside a static `TypeInfo`. Hot reload is the only
later writer: it takes a mutex, builds the next registry, migrates, and publishes a new `Arc`.
Readers hold the `Arc` they loaded; they never see a torn `TypeInfo`.

### Binary layout

```text
MERF
  magic:        b"MERF"            4
  format:       u16                (1 in v1)
  type_version: u16
  schema_hash:  u64                blake3 prefix of canonical TypeInfo
  body:         ...
struct body:
  presence:     bitset, one bit per field_id that exists in this version, packed
  fields:       in ascending field_id order, only the present ones
    primitive:  little-endian, packed (f64 = 8, bool = 1, no padding)
    string:     u32 byte length + utf-8
    list:       u32 count + elements
    nested:     a full MERF body (so a nested type can migrate on its own)
plain struct (#[reflect(plain)]):
  each field written little-endian, packed, no padding bytes
  legal only when a const assert says size_of::<T>() equals the packed size
  (so the Rust layout has no padding and is little-endian). No whole-struct memcpy.
```

`#[reflect(plain)]` is the fast path for math types and other POD. A layout change bumps
`type_version` and is not plain-compatible; the loader rejects a hash mismatch rather than
memcpying the wrong bytes. Non-plain bodies are what migrations edit, after a decode to `Value`.

### Versioning

Each `TypeInfo` carries `version: u16`, starting at 1. The derive stores it as
`#[reflect(version = N)]`. Rules, enforced by a unit test over the registry:

- New field with `#[reflect(default = ...)]`: version bump optional; old bytes load with the default because the presence bit is clear.
- Removed field: version bump required, plus a migration that drops the old id. Unknown field ids in an older file are kept until that migration runs.
- Renamed field: same id, new name, no migration. The id is the contract.
- Changed meaning: new id, migration from the old id, version bump.

A file whose `type_version` is newer than the binary fails with `ReflectError::FutureVersion`.
There is no silent skip.

### Patch and undo

`diff` walks two `Value`s and emits the smallest op list (a replaced struct is a list of field
sets, not a whole-value replace, unless more than half the fields changed). `apply` checks
ranges and enum variant names against `TypeInfo` before writing. Collaboration and the editor
store the forward patch and its inverse. This crate does not know about transactions; it only
makes patches that commute when they touch disjoint paths, and it documents that overlapping
paths do not commute.

### Cvars

A cvar is a `Reflect` value plus metadata: name, default, range, `restart: bool`, and an
optional setter. The kernel's `kernel.*` cvars are ordinary `#[cvar]` statics in the kernel
crate, which is why the kernel's doc asks for a kernel → reflect edge. Math cannot take that
edge. This crate registers `math.strict` and `math.assert_fp_env` with setters that call the
functions math already exposes. Diagnostics registers `mem.*` the same way against memory's
setters; duplicating them here would split ownership, so we do not.

Set rejects out-of-range values and, when `restart` is set, records `CVarChange::PendingRestart`
instead of mutating the live value. The agent surface and the editor both go through `CVar::set`.

A cvar the player may save carries `player_scope: Machine | Profile` and an optional `cost`
(`Gpu`, `Cpu`, `Vram`, `Latency`). Untagged cvars stay in the editor panel. [Player settings](../gameplay/player-settings.md)
lists the tagged ones and writes them through `CVar::set`. This crate does not store the
machine or profile files.

### What is deliberately slow

The `Value` path allocates. It is for tools, load, undo and agents. Per-tick replication must
not call `Reflect::as_value` on every component; replication generates codecs from `TypeInfo`
at startup (their doc) and then writes bits directly. A debug counter
`euc.reflect.value_encodes` makes accidental hot-path use visible. We register that counter
with [diagnostics](diagnostics.md); we do not own the registry.

## Public API sketch

Signatures only. These names are canonical.

```rust
// ---------- Trait ----------
pub trait Reflect: Send + Sync + 'static {
    fn type_info() -> &'static TypeInfo where Self: Sized;
    fn reflect_type(&self) -> &'static TypeInfo;
    fn as_value(&self) -> Value;
    fn apply_patch(&mut self, patch: &Patch) -> Result<(), ReflectError>;
}

// ---------- Registry ----------
pub struct TypeRegistry { /* Arc swap, map keyed by TypeInfo::path */ }
impl TypeRegistry {
    pub fn global() -> &'static TypeRegistry;
    pub fn register(&mut self, info: &'static TypeInfo);
    pub fn seal(&mut self);
    pub fn get(&self, path: &str) -> Option<&'static TypeInfo>;      // exact path
    pub fn resolve(&self, name: &str) -> Result<&'static TypeInfo, NameError>; // path or unique short name
    pub fn by_hash(&self, schema_hash: u64) -> Option<&'static TypeInfo>;
    pub fn iter(&self) -> impl Iterator<Item = &'static TypeInfo>;
}

#[derive(Clone, Debug)]
pub struct TypeInfo {
    pub name: &'static str,              // RigidBody, as written
    pub path: &'static str,              // euc_physics::RigidBody (ECS-22)
    pub version: u16,
    pub schema_hash: u64,
    pub kind: TypeKind,
    pub attrs: &'static [Attr],          // opaque, includes replicated/net if present
}

pub enum TypeKind {
    Primitive(PrimitiveKind),            // Bool, I32, I64, U32, U64, F32, F64, String
    Struct { fields: &'static [FieldInfo], plain: bool },
    Enum { variants: &'static [VariantInfo] },
    List { element: &'static TypeInfo },
    Map { key: &'static TypeInfo, value: &'static TypeInfo },
    Opaque { hint: OpaqueHint },         // Entity, AssetId, AssetRef
}

pub struct FieldInfo {
    pub name: &'static str,
    pub id: u16,                         // stable, never reused
    pub type_name: &'static str,
    pub attr: FieldAttr,
}

#[derive(Clone, Debug, Default)]
pub struct FieldAttr {
    pub range: Option<(f64, f64)>,
    pub unit: Option<&'static str>,
    pub hint: EditorHint,                // None, Slider, Color, EulerDegrees, Asset, Multiline
    pub default_literal: Option<&'static str>,
    pub extra: &'static [Attr],          // raw #[net] / #[replicated] field attrs
}

#[derive(Clone, Copy, Debug)]
pub struct Attr { pub name: &'static str, pub value: &'static str }

// ---------- Value, patch, migration ----------
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null, Bool(bool), I64(i64), U64(u64), F64(f64), String(String),
    Array(Vec<Value>), Map(Vec<(String, Value)>),
    Enum { variant: String, payload: Box<Value> },
}

#[derive(Clone, Debug)]
pub struct Patch { pub type_name: &'static str, pub ops: Vec<PatchOp> }
pub enum PatchOp {
    Set { path: Path, value: Value },
    Insert { path: Path, index: usize, value: Value },
    Remove { path: Path, index: usize },
    Replace { path: Path, value: Value },
}
pub struct Path { pub segments: SmallVec<[PathSeg; 4]> } // Field(u16) or Index(u32)

impl Patch {
    pub fn diff(before: &Value, after: &Value, ty: &TypeInfo) -> Patch;
    pub fn apply(&self, value: &mut Value, ty: &TypeInfo) -> Result<(), ReflectError>;
    pub fn inverse(&self) -> Patch;
}

pub struct Migration {
    pub type_name: &'static str,
    pub from: u16,
    pub to: u16,
    pub apply: fn(&mut Value) -> Result<(), ReflectError>,
}
impl Migration {
    pub fn register(self);
    /// Decode body, run the chain, re-encode. Errors if a step is missing.
    pub fn migrate(type_name: &str, from: u16, value: &mut Value) -> Result<(), ReflectError>;
}

// ---------- Codecs ----------
pub trait Serializer {
    fn serialize(value: &dyn Reflect, out: &mut Vec<u8>) -> Result<(), ReflectError>;
}
pub trait Deserializer {
    fn deserialize(ty: &TypeInfo, bytes: &[u8]) -> Result<Value, ReflectError>;
}

pub struct MerfBinary;   // implements Serializer + Deserializer; the fast path
pub struct RonText;
pub struct JsonText;

impl MerfBinary {
    /// Plain types only. Returns Err(NotPlain) otherwise so callers do not pretend.
    pub fn write_plain<T: Reflect + Copy>(value: &T, out: &mut Vec<u8>) -> Result<(), ReflectError>;
}

// ---------- Localisation key ----------
/// Stable localisation key: hash of a namespaced string id. Tables and lookup are ui-runtime's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocKey(pub u64);
impl LocKey {
    pub const fn from_id(id: &str) -> LocKey;           // FNV-1a 64; build step checks collisions
}

// ---------- Functions (for #[script_api]) ----------
pub struct FnInfo {
    pub name: &'static str,              // euc_gameplay::damage::apply
    pub params: &'static [(&'static str, &'static TypeInfo)],
    pub ret: Option<&'static TypeInfo>,
    pub attrs: &'static [Attr],          // stability, since
}
impl TypeRegistry {
    pub fn register_fn(&mut self, info: &'static FnInfo);
    pub fn functions(&self) -> impl Iterator<Item = &'static FnInfo>;
}

// ---------- Schema ----------
pub struct SchemaExport;
impl SchemaExport {
    /// JSON Schema 2020-12. `$id` = euc://schema/<type_name>/<version>.
    /// `minimum`/`maximum` from FieldAttr.range, `x-euc-unit`, `x-euc-hint`.
    pub fn json_schema(type_name: &str) -> Result<String, ReflectError>;
    pub fn write_registry(path: &Path) -> Result<(), ReflectError>;
}

// ---------- Cvars ----------
pub struct CVar<T: Reflect + Clone> { /* name, current, default, range, restart, setter */ }
impl<T: Reflect + Clone> CVar<T> {
    pub fn get(&self) -> T;
    pub fn set(&self, value: T) -> Result<CVarChange, ReflectError>;
    pub fn name(&self) -> &'static str;
}
pub enum CVarChange { Applied, PendingRestart }

/// `#[cvar(name = "kernel.tick_rate", default = 120, range = 10.0..=240.0, restart)]`
/// on a `static`.
pub struct CVarRegistry;
impl CVarRegistry {
    pub fn get(name: &str) -> Option<CVarRef>;     // type-erased
    pub fn set_value(name: &str, value: &Value) -> Result<CVarChange, ReflectError>;
    pub fn list() -> Vec<CVarDesc>;
}
pub struct CVarDesc { pub name: &'static str, pub type_name: &'static str, pub restart: bool, pub pending: bool, pub player_scope: Option<PlayerScope>, pub cost: Option<CostTag> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerScope { Machine, Profile }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostTag { Gpu, Cpu, Vram, Latency }

#[derive(thiserror::Error, Debug)]
pub enum ReflectError {
    #[error("unknown type {0}")]
    UnknownType(String),
    #[error("schema hash mismatch for {type_name}")]
    HashMismatch { type_name: String },
    #[error("{type_name} version {found} is newer than {supported}")]
    FutureVersion { type_name: String, found: u16, supported: u16 },
    #[error("no migration {type_name} {from} -> {to}")]
    MissingMigration { type_name: String, from: u16, to: u16 },
    #[error("value out of range for {field}: {value}")]
    OutOfRange { field: String, value: String },
    #[error("type {0} is not #[reflect(plain)]")]
    NotPlain(&'static str),
    #[error("{0}")]
    Message(String),
}
```

Math types (`Vec3`, `Quat`, `WorldPos`, `Transform`, `DAabb`, and the rest of the math public
surface) implement `Reflect` in this crate. Their text form is the RON tuples the math doc
specifies. `Entity` and `AssetId` stay opaque: the impls live next to those types' crates
(`euc_ecs`, `euc_asset_db`), which already depend on us.

## Data formats and schemas

- **Canonical type description** (the bytes we hash): UTF-8, sorted, `name\nversion\n` then lines `id name type_name attr_name=value` in `field_id` order. `schema_hash` is the first 8 bytes of blake3, little-endian. The same hash is what ECS snapshots and the replication registry must store.
- **MERF**: as in How it works. Magic `MERF`, format `1`, then `type_version`, `schema_hash`, body. Nested values are complete MERF blobs so a nested migration does not require the parent to know the inner layout.
- **RON**: human-editable assets and golden files. Structs are named maps (`(field: value)`), enums are `Variant(payload)`, floats print with enough digits to round-trip (`f64` via the math doc's 17 significant digits for `WorldPos`).
- **JSON**: agent and MCP payloads. Field names, not field ids. Enums are `{"variant": "...", "payload": ...}`. Numbers that do not fit `i64`/`u64` exactly are strings (`"u128"` for `AssetId`).
- **JSON Schema 2020-12**: `$schema` set, `$id` = `euc://schema/<type_name>/<version>`, `additionalProperties: false` on structs. Ranges become `minimum`/`maximum`. Units become `x-euc-unit`. Hints become `x-euc-hint`. Opaque handles become `{type: string, x-euc-hint: entity|asset}`.
- **Attribute value grammar** (Resolution (delegated review, 2026-10-29, REFL-04)): a string literal without a suffix is stored as its contents; an integer as base-10 digits without underscores or suffix; a float as written without underscores or suffix; a number's suffix must be one of Rust's (`i8`..`i128`, `isize`, `u8`..`u128`, `usize`, `f32`, `f64`); either may have a leading `-`; `true`/`false`; a word or `::` path without spaces, raw identifiers stored without `r#`; a range `[number](..|..=)[number]` with at least one end and no spaces, where `..=` always has an end. A bare key has no value. Anything else is a compile error. The owner of a namespace parses the text; reflection does not.
- **Patch JSON**: `{type, ops: [{op, path, value?}]}` where `path` is `/field_name/0/...` (names, not ids) so agents can write patches without the binary field table. Apply resolves names through `TypeInfo`.
- **Migration modules**: a `migrations/<type_name>.rs` file per historical step, registered at startup. They are code, not data, and they are human-reviewed.
- **Cvar file** (`cvars.ron`, user config, written by the editor): `{name: value}` for non-default cvars only. Restart-pending values are stored but not applied until the next boot; the file records `"pending": true` beside them.

**CVars this crate registers for other crates**

| CVar | Default | Notes |
|---|---|---|
| `math.strict` | false | Calls `det::set_strict`. Forced on in deterministic sessions by the kernel, not by us |
| `math.assert_fp_env` | true in debug | Math's own flag; we only expose it |

Kernel, ECS and every higher crate register their own `#[cvar]` statics. Memory's `mem.*` table is registered by [diagnostics](diagnostics.md). This crate's own cvars:

| CVar | Default | Notes |
|---|---|---|
| `reflect.trace_value_encodes` | false | When true, counts `as_value` calls into `euc.reflect.value_encodes` |
| `reflect.reject_unknown_fields` | true | RON/JSON load fails on a field not in `TypeInfo` |

## Integration points

| Module | Reflection consumes | Reflection provides |
|---|---|---|
| [memory](memory.md) | `MemTag::Reflect`, short-lived `Arena` for decode scratch | Nothing memory calls; memory stays below us |
| [math](math.md) | `det::set_strict` and the assert flag, as cvar setters | `Reflect` for every math type; `math.*` cvars |
| [diagnostics](diagnostics.md) | `Metrics::key` for `euc.reflect.value_encodes` | `Reflect` on `CrashReport` / `BudgetAlert`; `CVar` so diagnostics can mirror `mem.*` |
| [runtime-kernel](runtime-kernel.md) | — | `#[cvar]` and `Reflect` for `TickClock`, `FrameTime`, `LatencyMarker`. Kernel → reflect is the kernel doc's request; we do not depend on the kernel |
| [ecs](ecs.md) | — | `TypeInfo`, `Patch`, MERF. ECS maps `ComponentId` both ways and stores `schema_hash` in snapshots |
| [asset-pipeline](../assets/asset-pipeline.md), [asset-database](../assets/asset-database.md) | — | RON load/save, MERF for cooked metadata, `AssetRef` hint |
| [replication](../networking/replication.md) | — | Opaque `Attr` storage for `#[replicated]` / `#[net]`, schema hash, field ids. We do not interpret them |
| [scripting](../gameplay/scripting.md) | — | Registry re-seal on dylib reload; `#[script_api]` attribute and `FnInfo`; `ScriptApi` generation reads `TypeInfo` and `FnInfo` |
| [ui-runtime](../gameplay/ui-runtime.md) | — | `LocKey` (re-exported by `euc_ui`, which owns string tables and lookup) |
| [player-settings](../gameplay/player-settings.md), [narrative-cinematics](../gameplay/narrative-cinematics.md), [gameplay-framework](../gameplay/gameplay-framework.md), [input](../gameplay/input.md), [audio-engine](../audio/audio-engine.md) | — | `LocKey` for menu rows, subtitles, prompts and sound captions, with no UI edge |
| [platform](platform.md) | — | `#[cvar]` for `plat.*` (peer L0; platform's request) |
| editor-shell (studio) | — | Schema and `Patch` for the inspector and undo |
| collaboration (studio) | — | `Patch` as the operation payload |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` under `tools` | `SchemaExport` (the `$id`, `minimum`, `maximum`, `x-euc-unit` contract) and `reflect.*` commands |
| [verification](../ai-tooling/verification.md) | — | Canonical dumps for golden schema tests; migration fuzz target |

**Interface requests**

- **Math cvars and `Reflect` impls**: [math](math.md) asks us to host both, because math has no dependencies. Accepted. Impls and the two cvars live in this crate.
- **Kernel → reflect**: [runtime-kernel](runtime-kernel.md) asks to depend on us for `#[cvar]`. Accepted from this side. We will not take a dependency back.
- **Memory cvars stay in diagnostics**: [memory](memory.md) explicitly assigns mirrors to diagnostics and rejects a memory → reflection edge. We do not also register `mem.*`. If both crates did, the second registration would fail.
- **Schema shape**: [engine-mcp](../ai-tooling/engine-mcp.md) requires JSON Schema 2020-12, stable `$id`, `x-euc-unit`, `minimum`/`maximum`. `SchemaExport` does that.
- **Replication attributes**: [replication](../networking/replication.md) says field-level `#[net]` is read through us, while the `#[replicated]` macro stays in `euc_replication_macros`. We store opaque `Attr`s. We do not define `Replicated`, `ReplicationRegistry`, or `#[rpc]`. Resolution (delegated review, 2026-10-29, REFL-04): replication declares replicated state with `#[derive(Replicated)]` instead of an attribute macro. An attribute macro after `#[derive(Reflect)]` cannot add to reflection's output, and a derive helper of the same name silently shadows it. Reflection stores `replicated` and `net` and declares only `net`.
- **`AgentSurface` for a crate below L6**: same `euc_agent_surface` + `tools` exception engine-mcp requested. No dependency on `euc_engine_mcp`.
- **Settings files reader**: [materials-shaders](../rendering/materials-shaders.md), [player-settings](../gameplay/player-settings.md) and [navigation](../game-ai/navigation.md) need to read the settings catalogue and saved values from their agent surfaces, below `euc_knowledge`'s layer. Accepted (REFL-09): the reader lives in `settings::files` behind `project-files`; `euc_knowledge` re-exports it.
- **`LocKey`**: [ui-runtime](../gameplay/ui-runtime.md), [gameplay-framework](../gameplay/gameplay-framework.md), [player-settings](../gameplay/player-settings.md) and [narrative-cinematics](../gameplay/narrative-cinematics.md) asked for the newtype and its `const` hash to live here. Accepted. Gameplay uses `LocKey` directly, with no wrapper type; string tables and lookup stay in ui-runtime.
- **`#[script_api]` and free functions**: [scripting](../gameplay/scripting.md) asked us to host the attribute and reflect free functions. Accepted as `Attr`s plus `FnInfo`. Bindgen stays in scripting.
- **Platform and diagnostics → reflect (peer L0)**: [platform](platform.md) and [diagnostics](diagnostics.md) register cvars through `#[cvar]`. Accepted; we do not depend on either.

## Performance budgets

Measured on the console-baseline reference (README §2.1). Reflection is not on the per-tick
simulation critical path. The budgets below exist so a "convenient" `as_value` in a system
fails CI, and so asset load and editor edits stay interactive.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Registry lookup by name after seal | ≤ 30 ns | 80 ns | `bench_lookup` |
| `write_plain` of a 64 B POD | ≤ 5 ns | 15 ns | `bench_plain` (memcpy-class) |
| MERF encode, 256 B struct, non-plain | ≤ 80 ns | 200 ns | `bench_merf_struct` |
| MERF decode, same, to `Value` | ≤ 200 ns | 500 ns | `bench_merf_decode` |
| JSON Schema export, one 32-field struct | ≤ 0.05 ms | 0.2 ms | `bench_schema` |
| Full registry dump, 2,000 types | ≤ 20 ms | 50 ms | `bench_dump` |
| `Patch::diff` + `apply`, 32-field struct, 1 field changed | ≤ 1 µs | 3 µs | `bench_patch` |
| Cvar set, ranged `f32` | ≤ 50 ns | 150 ns | `bench_cvar` |
| `as_value` calls during a 60 Hz gameplay frame | 0 | 0 | counter `euc.reflect.value_encodes`, perf gate |
| Registry memory, 2,000 types | ≤ 4 MB | 8 MB | `MemTag::Reflect` |

Engine context: save/load and cook may use the `Value` path freely. A 60 Hz server tick
(README §2.4, ≤ 12 ms at 150 players in P6/P7) must not. Replication's generated codecs are
outside this table on purpose.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `serde` | 1.x (verify at implementation time) | 1 | Bootstrap RON/JSON adapters in P1, behind `Serializer`/`Deserializer` | Derive macros duplicate our `Reflect` derive if both are required; runtime format is not versioned | v1 may implement the text adapters with `serde` internally. Public API does not expose `Serialize`. v2 deletes the internal use once `Value` ↔ RON/JSON is hand-written. Why: two derives drift, and agents should see one schema |
| `ron` | 0.8.x or later 0.x | 1 | Text assets and golden files | Error messages are adequate; no schema | Keep as the RON parser even after serde leaves, or replace with a small parser if its API forces serde types into ours |
| `serde_json` | 1.x | 1 | Agent JSON and schema documents | DOM allocates, which is fine off the tick | Keep for JSON text. Not the binary path |
| `inventory` or `linkme` | latest stable | 0 | Distributed `Reflect` registration | Linker-dependent; must be tested on every platform | Keep. If a console linker cannot see the slice, registration falls back to an explicit plugin list (slower builds, still correct) |
| `blake3` | 1.x | 0 | `schema_hash` | — | Keep. Same algorithm as `ContentHash` |
| `bevy_reflect` | latest 0.x | Reference | Ideas for field access and "from reflect" | Tied to Bevy's type registry and not versioned the way saves need | Do not wrap. Our migration and field-id rules are the product |
| `jsonschema` | latest stable | 0 | Validate our own exporter's output in tests | Test-only | Keep in dev-dependencies |

Licences: MIT or Apache-2.0. No GPL. `serde` stays an implementation detail so a later removal does not touch callers.

## Everything needed to be fully operational

- **Macro crate** `euc_reflect_macros` with diagnostics that name the field and the attribute that failed.
- **Math impls** for the full math public surface, including `QuantizedQuat` and `WorldPos`, matching the math doc's text forms.
- **Registration** that runs before any world is created, and a `seal` called by the kernel at the end of plugin startup (the kernel calls us; we do not call the kernel).
- **`xtask schema`**: writes `registry.json` and per-type schema files, diffs them in CI.
- **Migration review rule**: a version bump without a new `Migration` or a `default` on every new field fails CI.
- **Editor**: inspector generated from `TypeInfo` (widget work is editor-shell (studio)); cvar panel from `CVarRegistry::list`.
- **Hot reload**: [scripting](../gameplay/scripting.md) calls the re-seal path and refuses the reload when `MissingMigration` is returned.
- **Docs**: rustdoc plus `AGENT.md` stating field-id stability and the "no `as_value` on the tick" rule.
- **CI**: schema golden, migration chain tests, plain-layout assertions, `forbid(unsafe_code)`.

### Definition of done (v1, P1)

- [ ] Derive, registry, seal, MERF, RON, JSON, cvars, and schema export work for structs, enums, lists and the math types.
- [ ] A type can gain a field with a default and still load P1-era bytes.
- [ ] A removed field without a migration fails the load with `MissingMigration`.
- [ ] `SchemaExport` output validates as JSON Schema 2020-12 and contains `$id`, `minimum`, `maximum`, `x-euc-unit`.
- [ ] `as_value` count during the P1 arcade frame is 0.
- [ ] No `serde` type in the public API.
- [ ] `#![forbid(unsafe_code)]`.

v2 (P4) adds the in-house text codecs, patch inverse used by the editor undo stack, and hot-reload re-seal. v3 (P7) adds stable cross-crate schema packages for mods (WASM sees the same `$id`s) and compile-fail tests that block a field-id reuse.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Round-trip MERF, RON and JSON for every math type and a fixture struct/enum/list | Byte-identical MERF; value-identical text |
| Unit | Presence bits: missing field loads the default; unknown id without migration errors | Both directions |
| Unit | `#[reflect(plain)]` size and align match the Rust type via `const` asserts | Compile-time |
| Property | Random `Value`s that match a `TypeInfo` survive encode → decode → encode | 10k cases; second encode equals the first |
| Property | `Patch::diff` then `apply` on a copy equals the target; `inverse` restores the source | 10k cases |
| Migration | Fixture chain v1 → v2 → v3 for one renamed-meaning type | Final value matches the hand-written expectation |
| Schema | Exported schema validates against the meta-schema; `$id` stable across two processes | Golden file |
| Negative | Out-of-range cvar set, future version, hash mismatch, unknown RON field | The four `ReflectError` variants, no panic |
| Perf | Table above | Hard limits block merge |
| Lint | Gameplay frame records zero `as_value` | Counter gate in the P1 game test |
| Fuzz | MERF and JSON decoders | 1 CPU-hour per night, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **Types and errors**: `TypeInfo`, `Value`, `ReflectError`, empty registry. Gate: compiles, `forbid(unsafe_code)`.
2. **Derive for structs and enums**, primitives, `Option`, `Vec`. Gate: registry dump stable across two links.
3. **MERF encode/decode** including presence bits and plain memcpy. Gate: round-trip and hash-mismatch tests.
4. **RON and JSON adapters** via `Value` (serde allowed internally). Gate: golden files.
5. **Migrations**. Gate: the v1→v3 fixture.
6. **Cvars**, including the two math setters. Gate: range rejection and pending-restart.
7. **`SchemaExport`**. Gate: meta-schema validation and the `$id` golden.
8. **`Patch`**. Gate: property test.
9. **Math `Reflect` impls**. Context: math doc's text forms and layouts. Gate: size asserts and RON golden for `WorldPos`.
10. **Hot-reload re-seal** (with scripting, P2+). Gate: reload a dylib that adds a defaulted field.
11. **`LocKey`**: newtype, `const` hash, collision check in `xtask loc-keys` (run by `check-deps`). Gate: known-id hash golden; a duplicate id fails the build.
12. **`#[script_api]` and `FnInfo`** (P2, with scripting bindgen). Gate: a test crate's annotated function appears in `functions()` with its attrs.

### Context to give agents

This doc's How it works and API sketch, the math layout table, and `AGENT.md`. For task 9, the
math doc's serialisation section verbatim. Do not give them the replication spec as a reason to
parse `#[replicated]` here.

### Invariants to put in every prompt

1. Field ids are stable and never reused. Renames keep the id.
2. A missing migration is a hard error. Do not drop unknown fields silently.
3. `#[reflect(plain)]` is only legal when a `const` assert says the bytes match the Rust layout.
4. No `serde` type in the public API.
5. `as_value` is not for per-tick code.
6. Do not interpret `#[replicated]` or `#[net]`. Store them as `Attr` (`replicated`, `replicated.<k>`, `net.<k>`) with canonical text values; check syntax and placement only.
7. `#![forbid(unsafe_code)]`.

### Known traps for agents

- Hashing the Rust memory layout instead of the canonical text description, so a field rename changes the hash.
- Using declaration order as the id after a field is removed, which reassigns every later id.
- Implementing `Reflect` for `Entity` inside this crate (it does not depend on ECS). Leave the impl in `euc_ecs`.
- Calling `as_value` inside a benchmark to "make the test easier" and disabling the counter gate.
- Registering `mem.*` here as well as in diagnostics.

### Human review required

Migration code, any change to the canonical hash input, the public `Reflect` trait, and the
decision to drop serde. Field-id reuse is a breaking change and needs a human even if CI is red.

## Agent surface

Registered under `reflect.` with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md). Type, schema and
cvar reads need `catalogue.read`. `reflect.apply` and `reflect.set_cvar` need `world.write` and are audited.
Applying a patch to a live component is not this command; that is `ecs.set`, which calls
`apply_patch` on the component.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `reflect.list_types` | `{prefix?}` | `[{type_name, version, schema_hash}]` | None |
| `reflect.schema` | `{type_name}` | JSON Schema document | None |
| `reflect.type_info` | `{type_name}` | `TypeInfo` as JSON | None |
| `reflect.diff` | `{type_name, before, after}` | `Patch` JSON | None |
| `reflect.validate` | `{type_name, value}` | `{ok}` or `ReflectError` | None |
| `reflect.migrate` | `{type_name, from, value}` | migrated `Value` | None (does not touch live data) |
| `reflect.list_cvars` | `{prefix?}` | `[CVarDesc + current]` | None |
| `reflect.set_cvar` | `{name, value}` | `{applied \| pending_restart}` | Sets the cvar or marks it pending |

Invariants exposed as `reflect.invariants`: the seven items above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P2 | Derive, MERF, RON/JSON via serde internally, cvars, schema export, math impls | Editor undo needs patches; serde types are leaking into compile times |
| v1.x | P3 | Opaque `Attr` path confirmed against `#[replicated]` / `#[net]` fixtures from the replication crate | Large-world saves need hot-reload migrations and faster dumps |
| v2 | P4 | In-house text codecs, `Patch` inverse, registry re-seal on hot reload | Modding needs a stable schema package outside the engine binary |
| v3 | P5–P7 | Schema packages with stable `$id`s for WASM mods, compile-fail tests for field-id reuse, optional code-generated codecs consumed by replication | — (10-year target) |

Roadmap: v1 at P1, editor hints at P2 (that is `EditorHint` on `FieldAttr`), replication
attributes at P3 (opaque `Attr`s, not a second parser), v2 at P4, v3 at P7.

## Risks and open questions

- **Two sources of schema.** If replication grows its own field list, agents will see two answers. Mitigation: replication's registry is a view over `TypeInfo::attrs`, tested by a fixture that fails when the attr is dropped.
- **Serde on the way out.** v1's internal serde can leak into public bounds if an agent "simplifies" a signature. Mitigation: a lint denies `serde` in the public rustdoc, and review of the public trait.
- **Linker registration on consoles.** `inventory`/`linkme` may not see the slice. Mitigation: explicit registration list as a tested fallback before P6 console work.
- **Hash stability vs rustfmt.** The canonical description is generated, not hand-formatted. Mitigation: the golden `registry.json` is what CI diffs, and the hash input is a single function with a unit test.
- **`f64` in JSON.** Agents and JSON both mishandle large integer ids. Mitigation: `AssetId` and `Entity` are strings in JSON, documented in the schema `x-euc-hint`.
- **Note (REFL-04):** the canonical type description for the schema hash includes `attr_name=value`. When the schema hash is built, a person should decide whether dotted (foreign) keys are part of it. Lean: exclude them, so a quantisation change does not alter save or snapshot hashes; replication hashes its own parsed registry.
- **Two declarations of a cvar.** Today the settings catalogue is the cvar registry (REFL-23). If `#[cvar]` statics are built, each must name a catalogue key with the same kind, default and range, and the export must check that. Whether `#[cvar]` stays in the design is open (`reviews/p4-other-ai-prs-ruling.md` §3).
- **Open question**: should `#[reflect(plain)]` types skip the per-field presence bitset forever, or only in v1? Current lean: plain means "no migration other than a version bump that rejects old bytes". Anything that needs a defaulted new field cannot be plain.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| REFL-D1 | Stable `field_id`, not declaration order, as the on-disk key | Renames and reorders must not break saves | Positional fields (fragile); names only (larger, slower) |
| REFL-D2 | Schema hash over a canonical text form | Same hash on every platform and every rustc | Hashing Rust's memory layout |
| REFL-D3 | Missing migration is a hard error | Silent drops have shipped corrupted saves in every engine that allowed them | Default-on-unknown |
| REFL-D4 | `Value` path is off the tick | Allocation and indirect calls do not belong in a 60–128 Hz server | Reflect-walking every replicated component |
| REFL-D5 | Opaque storage for replication attributes | `#[replicated]` is owned by `euc_replication`; interpreting it here would fork the protocol | Parsing net attributes in this crate |
| REFL-D6 | Math impls and `math.*` cvars live here; `mem.*` does not | Math asked us to host them. Memory asked diagnostics, and a second registrar would conflict | Registering both in this crate |
| REFL-D7 | JSON Schema 2020-12 with `x-euc-unit` | The engine-mcp doc already requires this shape | A custom schema language |
| REFL-D8 | Serde is internal in v1 and not in the public API | P1 text formats are free; a public serde bound becomes permanent | `#[derive(Serialize)]` as the engine's reflection |
| REFL-D9 | `#![forbid(unsafe_code)]`; plain types are field copies plus a size assert | A generic whole-struct memcpy needs `unsafe`, and this crate is not on the README allowlist | `unsafe` transmute of `&T` to bytes; a `bytemuck` dependency for the same thing |
| REFL-D10 | One process-wide registry, sealed | ECS already decided component ids are process-wide; types must match | Per-world registries |

