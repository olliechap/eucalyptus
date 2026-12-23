//! SCRIPT-21: the WIT package over generic fixtures: capability interfaces, the type mapping,
//! names and their collisions, refusals, and the WIT checker.

use std::path::Path;

use euc_reflect::{fn_info, TypeRegistry};
use euc_script::ApiVersion;
use euc_script_bindgen::{check_wit, Bindgen, Generated, Refusal, CAPABILITY_GROUPS};

pub mod fixture {
    use euc_ecs::Entity;
    use euc_reflect::{script_api, FromReflect, Reflect, ReflectError, Value};

    /// A point on a grid.
    #[script_api(stability = "stable", since = "2.0")]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Cell")]
    pub struct Cell {
        pub column: i32,
        pub row: i32,
    }

    /// A newtype.
    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Tag")]
    pub struct Tag(pub u32);

    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Span")]
    pub struct Span(pub f32, pub f32);

    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Facing")]
    pub enum Facing {
        North,
        South,
    }

    /// Every kind of case.
    #[script_api(event)]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Change")]
    pub enum Change {
        Cleared,
        Moved(Cell),
        Resized(f32, f32),
        Tagged { tag: Tag, by: Option<Entity> },
    }

    /// Fields whose names are WIT keywords.
    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Keywords")]
    pub struct Keywords {
        pub list: Vec<i64>,
        pub result: String,
    }

    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Nothing")]
    pub struct Nothing {}

    /// Holds itself through a list.
    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Tree")]
    pub struct Tree {
        pub children: Vec<Tree>,
    }

    /// Reflected by hand without describing itself.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Blob;

    impl Reflect for Blob {
        fn type_name(&self) -> &'static str {
            "Blob"
        }
        fn to_value(&self) -> Value {
            Value::Bool(true)
        }
    }

    impl FromReflect for Blob {
        fn from_value(_: &Value) -> Result<Self, ReflectError> {
            Ok(Blob)
        }
    }

    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::shapes::Holder")]
    pub struct Holder {
        pub blob: Blob,
    }

    /// Its WIT name is a function's.
    #[script_api]
    #[derive(Reflect, Clone, Debug, PartialEq)]
    #[reflect(path = "fixture::grid::Clash")]
    pub struct Clash {
        pub x: f32,
    }

    #[derive(Debug, Default)]
    pub struct Host;

    #[derive(Debug)]
    pub struct Failed;

    impl std::fmt::Display for Failed {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("failed")
        }
    }

    /// Reads a cell.
    #[script_api(call, path = "fixture::grid::cell_at", attr(capability = "ecs-read"))]
    pub fn cell_at(#[script_api(context)] host: &Host, entity: Entity) -> Cell {
        let _ = (host, entity);
        Cell { column: 0, row: 0 }
    }

    #[script_api(call, path = "fixture::grid::spawn_at", attr(capability = "spawn"))]
    pub fn spawn_at(cell: Cell, facing: Facing) -> Result<Entity, Failed> {
        let _ = (cell, facing);
        Err(Failed)
    }

    #[script_api(call, path = "fixture::grid::announce", attr(capability = "events"))]
    pub fn announce(change: Change, span: Span) -> Result<(), Failed> {
        let _ = (change, span);
        Ok(())
    }

    #[script_api(call, path = "fixture::grid::shout", attr(capability = "audio"))]
    pub fn shout(list: Vec<Tag>, r#type: Keywords) {
        let _ = (list, r#type);
    }

    #[script_api(call, path = "fixture::grid::ungrouped")]
    pub fn ungrouped() {}

    #[script_api(call, path = "fixture::grid::misgrouped", attr(capability = "physics"))]
    pub fn misgrouped() {}

    #[script_api(call, path = "fixture::grid::valueless", attr(capability))]
    pub fn valueless() {}

    #[script_api(
        call,
        path = "fixture::grid::sneaky_reader",
        attr(capability = "ecs-read")
    )]
    pub fn sneaky_reader(#[script_api(context)] host: &mut Host) {
        let _ = host;
    }

    #[script_api(call, path = "fixture::grid::writer", attr(capability = "ecs-write"))]
    pub fn writer(#[script_api(context)] host: &mut Host) {
        let _ = host;
    }

    #[script_api(call, path = "fixture::grid::hold", attr(capability = "storage"))]
    pub fn hold(holder: Holder) {
        let _ = holder;
    }

    #[script_api(call, path = "fixture::grid::grow", attr(capability = "storage"))]
    pub fn grow(tree: Tree) {
        let _ = tree;
    }

    #[script_api(call, path = "fixture::grid::clash", attr(capability = "log"))]
    pub fn clash() {}

    #[script_api(call, path = "fixture::grid::use_clash", attr(capability = "log"))]
    pub fn use_clash(value: Clash) {
        let _ = value;
    }

    #[script_api(call, path = "fixture::a_b::run_now", attr(capability = "net"))]
    pub fn run_now() {}

    #[script_api(call, path = "fixture::a::b_run_now", attr(capability = "net"))]
    pub fn b_run_now() {}
}

fn full() -> TypeRegistry {
    let mut r = TypeRegistry::new();
    r.register_script_type::<fixture::Cell>().unwrap();
    r.register_script_type::<fixture::Tag>().unwrap();
    r.register_script_type::<fixture::Span>().unwrap();
    r.register_script_type::<fixture::Facing>().unwrap();
    r.register_script_type::<fixture::Change>().unwrap();
    r.register_script_type::<fixture::Keywords>().unwrap();
    r.register_script_type::<fixture::Nothing>().unwrap();
    r.register_script_type::<fixture::Tree>().unwrap();
    r.register_script_type::<fixture::Holder>().unwrap();
    r.register_script_type::<fixture::Clash>().unwrap();
    for info in [
        fn_info!(fixture::cell_at),
        fn_info!(fixture::spawn_at),
        fn_info!(fixture::announce),
        fn_info!(fixture::shout),
        fn_info!(fixture::ungrouped),
        fn_info!(fixture::misgrouped),
        fn_info!(fixture::valueless),
        fn_info!(fixture::sneaky_reader),
        fn_info!(fixture::writer),
        fn_info!(fixture::hold),
        fn_info!(fixture::grow),
        fn_info!(fixture::clash),
        fn_info!(fixture::use_clash),
        fn_info!(fixture::run_now),
        fn_info!(fixture::b_run_now),
    ] {
        r.register_fn(info).unwrap();
    }
    r
}

const API: ApiVersion = ApiVersion::new(2, 3);

fn wit() -> String {
    Bindgen::new(&full(), API).wit()
}

fn refusal(path: &str) -> Refusal {
    let registry = full();
    Bindgen::new(&registry, API)
        .wit_refused()
        .into_iter()
        .find(|refusal| refusal.path == path)
        .unwrap_or_else(|| panic!("{path} is not refused"))
}

/// The text of interface `name`, from its opening line to its closing brace.
fn interface(wit: &str, name: &str) -> String {
    let start = wit
        .find(&format!("\ninterface {name} {{"))
        .unwrap_or_else(|| panic!("no interface {name}"));
    let end = start + wit[start..].find("\n}\n").map_or(0, |at| at + 3);
    wit[start..end].to_string()
}

#[test]
fn the_fixture_package_passes_the_checker() {
    let wit = wit();
    if let Err(e) = check_wit(&wit) {
        panic!("{e}\n{wit}");
    }
}

#[test]
fn the_golden_package_passes_the_checker() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(Generated::WIT);
    check_wit(&std::fs::read_to_string(path).unwrap()).unwrap();
}

#[test]
fn functions_go_to_their_capability_interface() {
    let wit = wit();
    assert!(interface(&wit, "ecs-read")
        .contains("    fixture-grid-cell-at: func(entity: entity) -> fixture-shapes-cell;"));
    assert!(interface(&wit, "spawn").contains("fixture-grid-spawn-at: func("));
    assert!(interface(&wit, "events").contains("fixture-grid-announce: func("));
    assert!(interface(&wit, "audio").contains("fixture-grid-shout: func("));
    assert!(interface(&wit, "ecs-write").contains("fixture-grid-writer: func();"));
    // Each interface uses exactly the types its functions name.
    assert!(interface(&wit, "ecs-read").contains("    use types.{entity, fixture-shapes-cell};"));
    assert!(
        interface(&wit, "ui").ends_with("interface ui {}\n") || wit.contains("interface ui {}")
    );
    // The world imports every group, in the spec's order, and exports the function the WASM host
    // calls (SCRIPT-07).
    let world: Vec<String> = CAPABILITY_GROUPS
        .iter()
        .map(|group| format!("    import {group};"))
        .collect();
    assert!(wit.contains(&format!(
        "world mod {{\n{}\n\n    /// Runs the manifest's system number `system` for fixed tick \
         `tick` of `dt` seconds.\n    export run-system: func(system: u32, tick: u64, dt: f64);\n}}",
        world.join("\n")
    )));
}

#[test]
fn a_function_without_a_group_is_refused() {
    assert!(refusal("fixture::grid::ungrouped")
        .reason
        .starts_with("it has no capability group: mark it `attr(capability = \"...\")`"));
    assert!(refusal("fixture::grid::valueless")
        .reason
        .starts_with("its `capability` attr has no value"));
}

#[test]
fn an_unknown_group_is_refused() {
    let reason = refusal("fixture::grid::misgrouped").reason;
    assert!(
        reason.starts_with("`physics` is not a capability group"),
        "{reason}"
    );
    assert!(
        reason.contains("`ecs-read`") && reason.contains("`log`"),
        "{reason}"
    );
}

#[test]
fn a_reader_with_a_mutable_context_is_refused() {
    let reason = refusal("fixture::grid::sneaky_reader").reason;
    assert!(
        reason.contains("`ecs-read`") && reason.contains("`&mut`"),
        "{reason}"
    );
    // A writer may take one.
    assert!(wit().contains("fixture-grid-writer: func();"));
}

#[test]
fn script_types_become_records_variants_enums_and_aliases() {
    let types = interface(&wit(), "types");
    assert!(types.contains("    type entity = u64;"));
    assert!(types.contains(
        "    /// A point on a grid.\n    /// `fixture::shapes::Cell`, a script value. Stability: stable, since 2.0.\n    record fixture-shapes-cell {\n        column: s32,\n        row: s32,\n    }"
    ));
    assert!(types.contains("    type fixture-shapes-tag = u32;"));
    assert!(types.contains("    type fixture-shapes-span = tuple<f32, f32>;"));
    assert!(
        types.contains("    enum fixture-shapes-facing {\n        north,\n        south,\n    }")
    );
    assert!(types.contains(
        "    variant fixture-shapes-change {\n        cleared,\n        moved(fixture-shapes-cell),\n        resized(tuple<f32, f32>),\n        tagged(fixture-shapes-change-tagged),\n    }"
    ));
    assert!(types.contains(
        "    record fixture-shapes-change-tagged {\n        tag: fixture-shapes-tag,\n        by: option<entity>,\n    }"
    ));
    assert!(types.contains("`fixture::shapes::Change`, a script event."));
}

#[test]
fn unmapped_types_refuse_what_reaches_them() {
    let empty = refusal("fixture::shapes::Nothing").reason;
    assert!(empty.contains("has no fields"), "{empty}");
    let recursive = refusal("fixture::shapes::Tree").reason;
    assert!(recursive.contains("holds itself"), "{recursive}");
    let grow = refusal("fixture::grid::grow").reason;
    assert!(
        grow.starts_with("parameter `tree`:") && grow.contains("holds itself"),
        "{grow}"
    );
    let opaque = refusal("fixture::shapes::Holder").reason;
    assert!(
        opaque.starts_with("field `blob` of `fixture::shapes::Holder`:")
            && opaque.contains("does not describe itself"),
        "{opaque}"
    );
    assert!(refusal("fixture::grid::hold")
        .reason
        .starts_with("parameter `holder`:"));
    let wit = wit();
    assert!(!wit.contains("fixture-shapes-tree"));
    assert!(!wit.contains("record fixture-shapes-holder"));
}

#[test]
fn colliding_names_are_both_refused() {
    let first = refusal("fixture::a_b::run_now").reason;
    let second = refusal("fixture::a::b_run_now").reason;
    assert_eq!(
        first,
        "its WIT name `fixture-a-b-run-now` is also `fixture::a::b_run_now`'s"
    );
    assert_eq!(
        second,
        "its WIT name `fixture-a-b-run-now` is also `fixture::a_b::run_now`'s"
    );
    // A type and a function: both go, and so does what uses the type.
    assert!(refusal("fixture::grid::clash")
        .reason
        .contains("`fixture::grid::Clash`"));
    assert!(refusal("fixture::grid::Clash")
        .reason
        .contains("`fixture::grid::clash`"));
    let user = refusal("fixture::grid::use_clash").reason;
    assert!(user.contains("`fixture::grid::Clash` is refused"), "{user}");
    assert!(!wit().contains("fixture-a-b-run-now: func"));
}

#[test]
fn keywords_are_escaped() {
    let wit = wit();
    assert!(wit.contains("    record fixture-shapes-keywords {\n        %list: list<s64>,\n        %result: string,\n    }"));
    assert!(wit.contains(
        "fixture-grid-shout: func(%list: list<fixture-shapes-tag>, %type: fixture-shapes-keywords);"
    ));
}

#[test]
fn fallible_functions_return_results() {
    let wit = wit();
    assert!(wit.contains(
        "fixture-grid-spawn-at: func(cell: fixture-shapes-cell, facing: fixture-shapes-facing) -> result<entity, string>;"
    ));
    assert!(wit.contains(
        "fixture-grid-announce: func(change: fixture-shapes-change, span: fixture-shapes-span) -> result<_, string>;"
    ));
}

#[test]
fn the_version_is_the_api_version_with_patch_zero() {
    assert!(wit().contains("\npackage euc:game@2.3.0;\n"));
    let registry = TypeRegistry::new();
    assert!(Bindgen::new(&registry, ApiVersion::new(0, 1))
        .wit()
        .contains("\npackage euc:game@0.1.0;\n"));
}

#[test]
fn refusals_are_listed_in_the_package() {
    let registry = full();
    let bindgen = Bindgen::new(&registry, API);
    let wit = bindgen.wit();
    let refused = bindgen.wit_refused();
    let tail = &wit[wit.find("// Not in this package:\n").unwrap()..];
    let listed: Vec<&str> = tail.lines().skip(1).collect();
    assert_eq!(listed.len(), refused.len());
    for (line, refusal) in listed.iter().zip(&refused) {
        assert_eq!(*line, format!("// - {}: {}", refusal.path, refusal.reason));
    }
    // In path order.
    let mut paths: Vec<&str> = refused.iter().map(|r| r.path.as_str()).collect();
    let unsorted = paths.clone();
    paths.sort_unstable();
    assert_eq!(paths, unsorted);
}

#[test]
fn the_output_does_not_depend_on_registration_order() {
    let forward = full();
    let mut backward = TypeRegistry::new();
    for info in forward.functions().collect::<Vec<_>>().into_iter().rev() {
        backward.register_fn(info).unwrap();
    }
    for info in forward.script_types().collect::<Vec<_>>().into_iter().rev() {
        backward.register_script_info(info).unwrap();
    }
    assert_eq!(
        Bindgen::new(&forward, API).wit(),
        Bindgen::new(&backward, API).wit()
    );
}

// The checker on hand-written text.

const GOOD: &str = r#"
// A comment, /* and a block */
/* outer /* nested */ still a comment */
package my:pkg@10.0.2;

interface shapes {
    /// A doc comment.
    record point { x: f32, y: f32 }
    variant shape { dot(point), line(tuple<point, point>), none }
    enum side { left, right }
    flags opts { a, b }
    type points = list<point>;
    type %type = option<points>;
    type HTTP-code = u16;
}

interface draw {
    use shapes.{point, points as many, %type};
    draw: func(at: point, more: many, t: %type) -> result<_, string>;
    clear: func();
    count: func() -> result<u32>;
    plain: func() -> result;
}

world app {
    import draw;
    export shapes;
}
"#;

#[test]
fn the_checker_accepts_a_hand_written_package() {
    check_wit(GOOD).unwrap();
}

fn rejected(text: &str) -> String {
    match check_wit(text) {
        Ok(()) => panic!("accepted:\n{text}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn the_checker_rejects_bad_identifiers() {
    let e = rejected("interface a { Mixed-case: func(); }");
    assert!(e.starts_with("line 1: not a WIT identifier"), "{e}");
    let e = rejected("interface a {\n  x-2d: func();\n}");
    assert!(e.starts_with("line 2: not a WIT identifier"), "{e}");
    let e = rejected("interface a { a_b: func(); }");
    assert!(e.contains("not a WIT identifier"), "{e}");
}

#[test]
fn the_checker_rejects_unknown_types() {
    let e = rejected("interface a {\n  f: func(p: point);\n}");
    assert_eq!(e, "line 2: no type `point` in interface `a`");
    let e = rejected("interface a { f: func(); g: func(p: f); }");
    assert!(e.contains("`f` is a function, not a type"), "{e}");
}

#[test]
fn the_checker_rejects_duplicate_names() {
    let e = rejected("interface a { type x = u8; record x { y: u8 } }");
    assert!(e.contains("`x` is defined twice in interface `a`"), "{e}");
    let e = rejected("interface a { record r { y: u8, y: u16 } }");
    assert!(e.contains("`y` appears twice in record `r`"), "{e}");
    let e = rejected("interface a { f: func(p: u8, p: u8); }");
    assert!(e.contains("parameter `p` appears twice"), "{e}");
    let e = rejected("interface a {}\nworld a {}");
    assert!(e.contains("`a` is defined twice in the package"), "{e}");
}

#[test]
fn the_checker_rejects_unknown_uses() {
    let e = rejected("interface a { use b.{x}; }");
    assert!(e.contains("no interface `b` in the package"), "{e}");
    let e = rejected("interface b { type y = u8; }\ninterface a { use b.{x}; }");
    assert!(e.contains("interface `b` has no type `x`"), "{e}");
    let e = rejected("interface a { use other:pkg/b.{x}; }");
    assert!(e.contains("another package is not supported"), "{e}");
}

#[test]
fn the_checker_rejects_empty_members() {
    for (text, what) in [
        ("interface a { record r {} }", "record `r` has no members"),
        ("interface a { variant v {} }", "variant `v` has no members"),
        ("interface a { enum e {} }", "enum `e` has no members"),
        ("interface a { flags f {} }", "flags `f` has no members"),
        ("interface a { type t = tuple<>; }", "`tuple<>` is empty"),
    ] {
        let e = rejected(text);
        assert!(e.contains(what), "{e}");
    }
}

#[test]
fn the_checker_rejects_recursive_types() {
    let e = rejected("interface a {\n  record r { next: option<r> }\n}");
    assert_eq!(e, "line 2: type `r` holds itself");
    let e = rejected(
        "interface a { record r { s: list<s> } }\ninterface b { use a.{r}; }\ninterface c { use b.{r}; type s = r; }",
    );
    assert!(e.contains("no type `s` in interface `a`"), "{e}");
    let e = rejected("interface a { record r { s: s } type s = list<r>; }");
    assert!(e.contains("holds itself"), "{e}");
}

#[test]
fn the_checker_rejects_unescaped_keywords() {
    let e = rejected("interface a { record r { list: u8 } }");
    assert!(e.contains("`list` is a keyword: write `%list`"), "{e}");
    let e = rejected("interface a { f: func(type: u8); }");
    assert!(e.contains("`type` is a keyword: write `%type`"), "{e}");
}

#[test]
fn the_checker_rejects_unknown_world_imports() {
    let e = rejected("interface a {}\nworld w {\n  import b;\n}");
    assert_eq!(e, "line 3: world `w`: no interface `b` in the package");
    let e = rejected("interface a {}\nworld w { import a; import a; }");
    assert!(e.contains("names `a` twice"), "{e}");
}

#[test]
fn the_checker_reads_functions_a_world_exports() {
    let world =
        |items: &str| format!("package a:b@0.1.0;\ninterface i {{}}\nworld w {{\n{items}\n}}\n");
    check_wit(&world(
        "import i;\nexport run: func(system: u32, dt: f64) -> option<string>;",
    ))
    .unwrap();
    assert!(rejected(&world("import run: func();")).contains("only as an exported function"));
    assert!(rejected(&world("export run: interface {}")).contains("only as an exported function"));
    assert!(rejected(&world("export run: func();\nexport run: func();")).contains("`run` twice"));
    assert!(rejected(&world("import i;\nexport i: func();")).contains("`i` twice"));
    assert!(rejected(&world("export run: func(at: vec3);")).contains("no type `vec3` in world `w`"));
}

#[test]
fn the_checker_reports_syntax_errors_with_their_line() {
    let e = rejected("package a:b@1.0.0;\n\ninterface x {\n  f: func(;\n}");
    assert_eq!(e, "line 4: expected an identifier, found `;`");
    let e = rejected("package a:b@1.0;");
    assert!(e.contains("MAJOR.MINOR.PATCH"), "{e}");
    let e = rejected("package a:b@01.0.0;");
    assert!(e.contains("leading zero"), "{e}");
    let e = rejected("interface a { resource r {} }");
    assert!(e.contains("not supported"), "{e}");
    let e = rejected("interface a { f: func() -> result<_>; }");
    assert!(e.contains("`result<_>` needs an error type"), "{e}");
    let e = rejected("interface a {\n /* open");
    assert_eq!(e, "line 2: a block comment is not closed");
    let e = rejected("interface a { f: func(); ");
    assert!(e.contains("interface `a` is not closed"), "{e}");
}
