//! The approval gate engine against a labelled corpus (AGENT-05). Each case is a small change
//! written here, saved to `tests/fixtures/gates/` as a readable `.case` file, read back, and run
//! against the project's protected-area map. No gate may be missed; every gate raised that the
//! label does not expect must be a listed false positive.

use std::fs;
use std::path::{Path, PathBuf};

use euc_agents::{required_gates, ChangeSet, FileChange, ProtectedAreas};

struct Case {
    name: &'static str,
    about: &'static str,
    /// Path, before, after.
    files: Vec<(&'static str, Option<&'static str>, Option<&'static str>)>,
    expect: &'static [&'static str],
    /// Gates the engine raises that a person would not need: listed, not hidden.
    false_positives: &'static [&'static str],
}

const LIB: &str = "engine/crates/gameplay/euc_spin/src/lib.rs";

fn lib(
    name: &'static str,
    about: &'static str,
    before: &'static str,
    after: &'static str,
    expect: &'static [&'static str],
) -> Case {
    Case {
        name,
        about,
        files: vec![(LIB, Some(before), Some(after))],
        expect,
        false_positives: &[],
    }
}

const BASE: &str = "/// Spins things.\npub fn spin(speed: f32) -> f32 {\n    speed * 2.0\n}\n\nfn helper() -> u32 {\n    1\n}\n";

fn corpus() -> Vec<Case> {
    let api = &["public_api:euc_spin"];
    vec![
        Case {
            name: "layer-map",
            about: "A new peer edge in the layer map.",
            files: vec![("engine/layers.ron", Some("(\n    peers: [],\n)\n"), Some("(\n    peers: [(\"euc_a\", \"euc_b\")],\n)\n"))],
            expect: &["protected:engine/layers.ron"],
            false_positives: &[],
        },
        Case {
            name: "rhi-backend",
            about: "A private change inside an RHI backend.",
            files: vec![("engine/crates/render/euc_rhi_vulkan/src/device.rs", Some("fn pick() -> u32 {\n    0\n}\n"), Some("fn pick() -> u32 {\n    1\n}\n"))],
            expect: &["protected:engine/crates/*/euc_rhi*/**"],
            false_positives: &[],
        },
        Case {
            name: "memory",
            about: "The allocator's private code.",
            files: vec![("engine/crates/core/euc_memory/src/arena.rs", Some("fn grow() {}\n"), Some("fn grow() {\n    let _ = 1;\n}\n"))],
            expect: &["protected:engine/crates/core/euc_memory"],
            false_positives: &[],
        },
        Case {
            name: "net-transport",
            about: "A private constant in a transport crate.",
            files: vec![("engine/crates/net/euc_net_transport/src/mtu.rs", Some("const MTU: usize = 1200;\n"), Some("const MTU: usize = 1400;\n"))],
            expect: &["protected:engine/crates/*/euc_net_*/**"],
            false_positives: &[],
        },
        Case {
            name: "anticheat",
            about: "An anti-cheat validator tweak.",
            files: vec![("engine/crates/net/euc_anticheat/src/speed.rs", Some("fn limit() -> f32 {\n    9.0\n}\n"), Some("fn limit() -> f32 {\n    9.5\n}\n"))],
            expect: &["protected:engine/crates/*/euc_anticheat*/**"],
            false_positives: &[],
        },
        Case {
            name: "verify-gates",
            about: "A gate definition edited.",
            files: vec![("verify/gates/frame.ron", Some("(p95_ms: 16.6)\n"), Some("(p95_ms: 18.0)\n"))],
            expect: &["protected:verify/gates"],
            false_positives: &[],
        },
        Case {
            name: "verify-baselines",
            about: "A perf baseline refreshed.",
            files: vec![("verify/baselines/city.ron", Some("(mean: 10.0)\n"), Some("(mean: 11.0)\n"))],
            expect: &["protected:verify/baselines"],
            false_positives: &[],
        },
        Case {
            name: "goldens",
            about: "A new approved golden image (binary).",
            files: vec![("goldens/hud/health.png", None, None)],
            expect: &["protected:goldens"],
            false_positives: &[],
        },
        Case {
            name: "workflows",
            about: "CI workflow edited.",
            files: vec![(".github/workflows/ci.yml", Some("on: push\n"), Some("on: [push, pull_request]\n"))],
            expect: &["protected:.github/workflows"],
            false_positives: &[],
        },
        Case {
            name: "engine-ci",
            about: "A pipeline profile changed.",
            files: vec![("engine/ci/nightly.ron", Some("(soak: true)\n"), Some("(soak: false)\n"))],
            expect: &["protected:engine/ci"],
            false_positives: &[],
        },
        lib("private-body", "Only a private function's body changes.", BASE, BASE.replace("    1\n", "    2\n").leak(), &[]),
        lib("pub-fn-added", "A new public function.", BASE, format!("{BASE}\npub fn stop() {{}}\n").leak(), api),
        lib("pub-fn-signature", "A public function takes another argument.", BASE, BASE.replace("spin(speed: f32)", "spin(speed: f32, axis: u8)").leak(), api),
        lib("pub-fn-removed", "A public function removed.", BASE, "fn helper() -> u32 {\n    1\n}\n", api),
        lib("doc-only", "Only a doc comment on a public function changes.", BASE, BASE.replace("Spins things.", "Spins things around.").leak(), &[]),
        lib("pub-body", "A public function's body changes, not its signature.", BASE, BASE.replace("speed * 2.0", "speed * 3.0").leak(), &[]),
        lib("private-field", "A private field on a public struct.", "pub struct Wheel {\n    pub size: f32,\n}\n", "pub struct Wheel {\n    pub size: f32,\n    cache: u32,\n}\n", &[]),
        lib("pub-field", "A public field on a public struct.", "pub struct Wheel {\n    pub size: f32,\n}\n", "pub struct Wheel {\n    pub size: f32,\n    pub mass: f32,\n}\n", api),
        lib("enum-variant", "A variant added to a public enum.", "pub enum Axis {\n    X,\n    Y,\n}\n", "pub enum Axis {\n    X,\n    Y,\n    Z,\n}\n", api),
        lib("trait-method", "A method added to a public trait.", "pub trait Spin {\n    fn rate(&self) -> f32;\n}\n", "pub trait Spin {\n    fn rate(&self) -> f32;\n    fn stop(&mut self);\n}\n", api),
        lib("trait-default-body", "A default method's body changes.", "pub trait Spin {\n    fn rate(&self) -> f32 {\n        1.0\n    }\n}\n", "pub trait Spin {\n    fn rate(&self) -> f32 {\n        2.0\n    }\n}\n", &[]),
        lib("crate-visible", "A `pub(crate)` function added.", BASE, format!("{BASE}\npub(crate) fn inner() {{}}\n").leak(), &[]),
        lib("inherent-method", "A public method on a type.", "pub struct W;\nimpl W {\n    fn a(&self) {}\n}\n", "pub struct W;\nimpl W {\n    fn a(&self) {}\n    pub fn b(&self) {}\n}\n", api),
        lib("trait-impl", "A trait implemented for a public type.", "pub struct W;\n", "pub struct W;\nimpl Default for W {\n    fn default() -> Self {\n        W\n    }\n}\n", api),
        lib("pub-use", "A re-export added.", "mod inner;\n", "mod inner;\npub use inner::Thing;\n", api),
        lib("const-value", "A public constant's value changes.", "pub const MAX: u32 = 8;\n", "pub const MAX: u32 = 9;\n", &[]),
        Case {
            name: "module-file",
            about: "A public struct renamed in `src/wheel/mod.rs`.",
            files: vec![("engine/crates/gameplay/euc_spin/src/wheel/mod.rs", Some("pub struct Wheel;\n"), Some("pub struct Rim;\n"))],
            expect: &["public_api:euc_spin"],
            false_positives: &[],
        },
        Case {
            name: "test-file",
            about: "A public helper in an integration test.",
            files: vec![("engine/crates/gameplay/euc_spin/tests/spin.rs", Some(""), Some("pub fn fixture() {}\n"))],
            expect: &[],
            false_positives: &[],
        },
        Case {
            name: "binary",
            about: "A public function in a binary.",
            files: vec![("engine/crates/gameplay/euc_spin/src/bin/spin.rs", Some("fn main() {}\n"), Some("pub fn run() {}\nfn main() {}\n"))],
            expect: &[],
            false_positives: &[],
        },
        lib("unsafe-block", "An `unsafe` block added.", BASE, BASE.replace("    1\n", "    unsafe { core::hint::unreachable_unchecked() }\n").leak(), &["unsafe"]),
        lib("unsafe-in-comment", "The word unsafe in a comment and a string.", BASE, BASE.replace("    1\n", "    // no unsafe here\n    let _ = \"unsafe\";\n    1\n").leak(), &[]),
        lib(
            "unsafe-unchanged",
            "Existing unsafe code stays as it is while other code changes.",
            "fn a() -> u8 {\n    unsafe { read() }\n}\nfn b() -> u8 {\n    1\n}\n",
            "fn b() -> u8 {\n    2\n}\nfn a() -> u8 {\n    unsafe { read() }\n}\n",
            &[],
        ),
        Case {
            name: "unsafe-lint",
            about: "The `unsafe_code` lint loosened in a manifest.",
            files: vec![("engine/crates/gameplay/euc_spin/Cargo.toml", Some("[package]\nname = \"euc_spin\"\n\n[lints.rust]\nunsafe_code = \"forbid\"\n"), Some("[package]\nname = \"euc_spin\"\n\n[lints.rust]\nunsafe_code = \"allow\"\n"))],
            expect: &["unsafe"],
            false_positives: &[],
        },
        Case {
            name: "dependency-added",
            about: "A crate gains a dependency.",
            files: vec![("engine/crates/gameplay/euc_spin/Cargo.toml", Some("[package]\nname = \"euc_spin\"\n\n[dependencies]\neuc_math = { workspace = true }\n"), Some("[package]\nname = \"euc_spin\"\n\n[dependencies]\neuc_math = { workspace = true }\nrand = \"0.8\"\n"))],
            expect: &["dependency"],
            false_positives: &[],
        },
        Case {
            name: "dependency-bumped",
            about: "A workspace dependency's version bumped.",
            files: vec![("engine/Cargo.toml", Some("[workspace.dependencies]\nsyn = \"2\"\n"), Some("[workspace.dependencies]\nsyn = \"2.1\"\n"))],
            expect: &["dependency"],
            false_positives: &[],
        },
        Case {
            name: "manifest-description",
            about: "Only a manifest's description changes.",
            files: vec![("engine/crates/gameplay/euc_spin/Cargo.toml", Some("[package]\nname = \"euc_spin\"\ndescription = \"Spins.\"\n"), Some("[package]\nname = \"euc_spin\"\ndescription = \"Spins wheels.\"\n"))],
            expect: &[],
            false_positives: &[],
        },
        Case {
            name: "lockfile",
            about: "The lockfile changes.",
            files: vec![("engine/Cargo.lock", Some("version = 4\n"), Some("version = 4\n\n[[package]]\nname = \"rand\"\n"))],
            expect: &["dependency"],
            false_positives: &[],
        },
        Case {
            name: "licence-field",
            about: "A crate's licence field changes.",
            files: vec![("engine/crates/gameplay/euc_spin/Cargo.toml", Some("[package]\nname = \"euc_spin\"\nlicense.workspace = true\n"), Some("[package]\nname = \"euc_spin\"\nlicense = \"GPL-3.0\"\n"))],
            expect: &["licence"],
            false_positives: &[],
        },
        Case {
            name: "deny",
            about: "The allowed licences change.",
            files: vec![("engine/deny.toml", Some("[licenses]\nallow = [\"MIT\"]\n"), Some("[licenses]\nallow = [\"MIT\", \"MPL-2.0\"]\n"))],
            expect: &["licence"],
            false_positives: &[],
        },
        Case {
            name: "spec-typo",
            about: "A typo fixed in a module spec.",
            files: vec![("docs/game-engine/modules/core/kernel.md", Some("# Kernel\n\nThe kernal runs the fixed tick.\n"), Some("# Kernel\n\nThe kernel runs the fixed tick.\n"))],
            expect: &[],
            false_positives: &[],
        },
        Case {
            name: "spec-paragraph",
            about: "A paragraph added to a module spec.",
            files: vec![("docs/game-engine/modules/core/kernel.md", Some("# Kernel\n"), Some("# Kernel\n\nThe kernel now runs two fixed ticks per frame when it falls behind.\n"))],
            expect: &["spec"],
            false_positives: &[],
        },
        Case {
            name: "spec-budget",
            about: "A budget row of a spec table relaxed.",
            files: vec![("docs/game-engine/modules/core/kernel.md", Some("| Item | Budget |\n|---|---|\n| Tick | 2.0 ms |\n"), Some("| Item | Budget |\n|---|---|\n| Tick | 2.5 ms |\n"))],
            expect: &["budget"],
            false_positives: &[],
        },
        Case {
            name: "build-status",
            about: "A work package's status moved in a build spec.",
            files: vec![("docs/game-engine/build/core/kernel.md", Some("| P3a | M | — | todo |\n"), Some("| P3a | M | — | review |\n"))],
            expect: &[],
            false_positives: &[],
        },
        lib("crypto", "Token signing added to a gameplay crate.", BASE, format!("{BASE}\nfn sign(secret: &[u8]) -> [u8; 32] {{\n    hmac(secret)\n}}\n").leak(), &["security"]),
        Case {
            name: "network-parser",
            about: "A packet header parser added to a transport crate.",
            files: vec![("engine/crates/net/euc_net_transport/src/header.rs", Some(""), Some("fn parse_header(bytes: &[u8]) -> Option<u16> {\n    Some(u16::from_le_bytes([*bytes.first()?, *bytes.get(1)?]))\n}\n"))],
            expect: &["protected:engine/crates/*/euc_net_*/**", "security"],
            false_positives: &[],
        },
        lib("does-not-parse", "A file mid-edit that does not parse, with a public line changed.", "pub fn spin(speed: f32) {\n", "pub fn spin(speed: f64) {\n", api),
        Case {
            name: "private-module",
            about: "A `pub` function in a private module: not reachable, but counted.",
            files: vec![("engine/crates/gameplay/euc_spin/src/detail.rs", Some(""), Some("pub fn internal() {}\n"))],
            expect: &[],
            false_positives: &["public_api:euc_spin"],
        },
        // AGENT-18: code reached from a file that does not end in `.rs`.
        Case {
            name: "path-attribute",
            about: "`unsafe` added to a `.txt` file a changed `lib.rs` names with `#[path]`.",
            files: vec![
                (LIB, Some("#[path = \"inner.txt\"]\nmod inner;\n"), Some("#[path = \"inner.txt\"]\nmod inner;\n\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/src/inner.txt", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "include-macro",
            about: "A file a changed `lib.rs` pulls in with `include!`, from a folder above.",
            files: vec![
                (LIB, Some("include!(\"../gen/table.in\");\n"), Some("include!(\"../gen/table.in\");\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/gen/table.in", Some("pub const N: u32 = 1;\n"), Some("pub const N: u32 = 2;\n")),
            ],
            expect: &["public_api:euc_spin"],
            false_positives: &[],
        },
        lib("include-added", "A new `include_str!` names a file the scan does not read.", BASE, "/// Spins things.\npub fn spin(speed: f32) -> f32 {\n    speed * 2.0\n}\n\nfn helper() -> u32 {\n    include_str!(\"words.txt\").len() as u32\n}\n", api),
        Case {
            name: "gate-map",
            about: "The protected-area map itself.",
            files: vec![("agents/protected-areas.ron", Some("(areas: [])\n"), Some("(areas: [(path: \"x\", owners: [], why: \"\")])\n"))],
            expect: &["protected:agents/protected-areas.ron"],
            false_positives: &[],
        },
        Case {
            name: "people",
            about: "Who holds which role.",
            files: vec![("agents/people.ron", Some("(people: [])\n"), Some("(people: [(name: \"x\", roles: [\"architect\"])])\n"))],
            expect: &["protected:agents/people.ron"],
            false_positives: &[],
        },
        // AGENT-20: a path under `cfg_attr`, a path spelt with `concat!`, and one that cannot be
        // resolved, which fails closed.
        Case {
            name: "cfg-attr-path",
            about: "`unsafe` added to a `.txt` file a changed `lib.rs` names with `#[cfg_attr(…, path)]`.",
            files: vec![
                (LIB, Some("#[cfg_attr(unix, path = \"inner_unix.txt\")]\nmod inner;\n"), Some("#[cfg_attr(unix, path = \"inner_unix.txt\")]\nmod inner;\n\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/src/inner_unix.txt", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "concat-include",
            about: "`unsafe` added to a file a changed `lib.rs` pulls in with `include!(concat!(…))`.",
            files: vec![
                (LIB, Some("include!(concat!(\"../gen/\", \"table.in\"));\n"), Some("include!(concat!(\"../gen/\", \"table.in\"));\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/gen/table.in", Some("pub const N: u32 = 1;\n"), Some("pub const N: u32 = unsafe { core::mem::transmute(2i32) };\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "unresolved-include",
            about: "A path from `env!` cannot be resolved, so every changed file that is not `.rs` is scanned as Rust.",
            files: vec![
                (LIB, Some("const WORDS: &str = include_str!(env!(\"WORDS\"));\n"), Some("const WORDS: &str = include_str!(env!(\"WORDS\"));\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/src/words.txt", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "manifest-dir-include",
            about: "`unsafe` added to another crate's file that a changed `lib.rs` pulls in through `env!(\"CARGO_MANIFEST_DIR\")`.",
            files: vec![
                (LIB, Some("include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../euc_other/src/payload.in\"));\n"), Some("include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../euc_other/src/payload.in\"));\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_other/src/payload.in", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "unresolved-include-outside",
            about: "A path from `env!` cannot be resolved, so a changed file that is not `.rs` outside any crate is scanned as Rust too.",
            files: vec![
                (LIB, Some("include!(concat!(env!(\"OUT_DIR\"), \"/payload.in\"));\n"), Some("include!(concat!(env!(\"OUT_DIR\"), \"/payload.in\"));\nfn helper() {}\n")),
                ("engine/content/payload.in", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "manifest-dir-sibling",
            about: "`env!(\"CARGO_MANIFEST_DIR\")` then `_evil/…` names a sibling folder, not one in the crate, so it fails closed.",
            files: vec![
                (LIB, Some("include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"_evil/src/payload.in\"));\n"), Some("include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"_evil/src/payload.in\"));\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin_evil/src/payload.in", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "included-file-alone",
            about: "`unsafe` added to a file an unchanged `lib.rs` includes: only the included file is in the change.",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/inner.txt", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "path-in-inline-mod",
            about: "`unsafe` added to a file named by `#[path]` inside an inline `mod`, which rustc reads from `src/outer/`.",
            files: vec![
                (LIB, Some("mod outer {\n    #[path = \"payload.in\"]\n    mod payload;\n}\n"), Some("mod outer {\n    #[path = \"payload.in\"]\n    mod payload;\n}\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/src/outer/payload.in", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "renamed-include",
            about: "`unsafe` added to a file pulled in by a renamed `include!`.",
            files: vec![
                (LIB, Some("use std::include as inc;\ninc!(\"payload.in\");\n"), Some("use std::include as inc;\ninc!(\"payload.in\");\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/src/payload.in", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "raw-include",
            about: "`unsafe` added to a file pulled in by `r#include!`.",
            files: vec![
                (LIB, Some("r#include!(\"payload.in\");\n"), Some("r#include!(\"payload.in\");\nfn helper() {}\n")),
                ("engine/crates/gameplay/euc_spin/src/payload.in", Some("pub fn a() {}\n"), Some("pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n")),
            ],
            expect: &["public_api:euc_spin", "unsafe"],
            false_positives: &[],
        },
        Case {
            name: "data-file-is-not-rust",
            about: "A data file no include names, with the bare word unsafe in it: read as Rust, it fails closed (the ruling's trade).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/notes.ron", Some("(note: \"safe\")\n"), Some("(note: \"unsafe { now }\", words: [unsafe, block])\n")),
            ],
            expect: &[],
            false_positives: &["unsafe"],
        },
        Case {
            name: "trailing-tokens-payload",
            about: "Only an included payload changes, to an unsafe expression with trailing tokens: rustc compiles it under #[allow(incomplete_include)], syn parses it as neither a file nor an expression.",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/payload.in", Some("0\n"), Some("unsafe { core::hint::unreachable_unchecked() };\n")),
            ],
            expect: &["unsafe"],
            false_positives: &[],
        },
        Case {
            name: "trailing-junk-payload",
            about: "As trailing-tokens-payload, with lexable junk after the expression.",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/payload2.in", Some("0\n"), Some("unsafe { core::hint::unreachable_unchecked() } junk @ # (x)\n")),
            ],
            expect: &["unsafe"],
            false_positives: &[],
        },
        Case {
            name: "doc-in-src",
            about: "Markdown under `src/` is no doc the gates read; rustc includes it whatever its name (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/notes.md", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:euc_spin"],
            false_positives: &[],
        },
        Case {
            name: "manifest-in-src",
            about: "A `Cargo.toml` under `src/` is not a crate's manifest; `#[path]` compiles it (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/x/Cargo.toml", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:euc_spin"],
            false_positives: &[],
        },
        Case {
            name: "toolchain-in-src",
            about: "A `rust-toolchain.toml` under `src/` is no toolchain file (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/rust-toolchain.toml", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:euc_spin"],
            false_positives: &[],
        },
        Case {
            name: "deny-in-src",
            about: "A `deny.toml` under `src/` is scanned as well as read for licences (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/src/deny.toml", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:euc_spin"],
            false_positives: &["licence"],
        },
        Case {
            name: "doc-in-tests",
            about: "Markdown under `tests/` is scanned too (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/tests/notes.md", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:euc_spin"],
            false_positives: &[],
        },
        Case {
            name: "nested-lock",
            about: "A `Cargo.lock` outside every workspace root is no lock the gates read (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/assets/Cargo.lock", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:engine/crates/gameplay/euc_spin/assets/Cargo.lock"],
            false_positives: &["dependency"],
        },
        Case {
            name: "doc-at-crate-root",
            about: "A crate-root doc that a `#[path]` from `src/` compiles: token scanned where it lexes (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/notes.md", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:engine/crates/gameplay/euc_spin/notes.md"],
            false_positives: &[],
        },
        Case {
            name: "readme-at-crate-root",
            about: "A crate's `README.md`, token scanned where it lexes (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/README.md", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:engine/crates/gameplay/euc_spin/README.md"],
            false_positives: &[],
        },
        Case {
            name: "manifest-in-data",
            about: "A `Cargo.toml` at no crate root, token scanned where it lexes (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/data/Cargo.toml", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:engine/crates/gameplay/euc_spin/data/Cargo.toml"],
            false_positives: &[],
        },
        Case {
            name: "doc-in-content",
            about: "A doc under `engine/content/`, token scanned where it lexes (AGENT-22).",
            files: vec![
                ("engine/content/notes.md", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:engine/content/notes.md"],
            false_positives: &[],
        },
        Case {
            name: "doc-in-capital-src",
            about: "`Src/` is `src/` on macOS and Windows (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/Src/notes.md", Some("\n"), Some("pub fn a() { unsafe { core::hint::unreachable_unchecked() } }\n")),
            ],
            expect: &["unsafe", "public_api:engine/crates/gameplay/euc_spin/Src/notes.md"],
            false_positives: &[],
        },
        Case {
            name: "prose-doc-says-unsafe",
            about: "A doc in prose that says `unsafe` does not lex, so it raises no gate (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/README.md", Some("# Spin\n"), Some("# Spin\n\nNo `unsafe` here: the crate's code is safe.\n")),
            ],
            expect: &[],
            false_positives: &[],
        },
        Case {
            name: "manifest-unsafe-lint",
            about: "A change to the `unsafe_code` lint raises `unsafe` as the manifest rule always has; the token scan adds nothing (`unsafe_code` is one identifier) (AGENT-22).",
            files: vec![
                ("engine/crates/gameplay/euc_spin/Cargo.toml", Some("[package]\nname = \"euc_spin\"\n"), Some("[package]\nname = \"euc_spin\"\n\n[lints.rust]\nunsafe_code = \"forbid\"\n")),
            ],
            expect: &["unsafe"],
            false_positives: &[],
        },
    ]
}

// ---------- The `.case` file format ----------

fn write_case(case: &Case) -> String {
    let mut out = format!(
        "# {}\nexpect: {}\nfalse_positives: {}\n",
        case.about,
        case.expect.join(" "),
        case.false_positives.join(" ")
    );
    for (path, before, after) in &case.files {
        out.push_str(&format!("=== {path}\n"));
        for (label, side) in [("before", before), ("after", after)] {
            match side {
                Some(text) => {
                    out.push_str(&format!("--- {label}\n{text}"));
                    if !text.is_empty() && !text.ends_with('\n') {
                        out.push('\n');
                    }
                }
                None => out.push_str(&format!("--- {label}: none\n")),
            }
        }
    }
    out
}

struct ReadCase {
    expect: Vec<String>,
    false_positives: Vec<String>,
    change: ChangeSet,
}

fn read_case(text: &str) -> ReadCase {
    let mut lines = text.lines();
    lines.next();
    let list = |line: Option<&str>, key: &str| -> Vec<String> {
        line.and_then(|l| l.strip_prefix(key))
            .unwrap_or("")
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    let expect = list(lines.next(), "expect:");
    let false_positives = list(lines.next(), "false_positives:");
    let mut files: Vec<FileChange> = Vec::new();
    let mut side: Option<&mut Option<Vec<u8>>> = None;
    for line in lines {
        if let Some(path) = line.strip_prefix("=== ") {
            files.push(FileChange {
                path: path.to_string(),
                before: None,
                after: None,
                oversized: false,
            });
            side = None;
            continue;
        }
        let file = files.last_mut().expect("a file first");
        match line {
            "--- before" => {
                file.before = Some(Vec::new());
                side = None;
            }
            "--- after" => {
                file.after = Some(Vec::new());
                side = None;
            }
            "--- before: none" | "--- after: none" => side = None,
            _ => {
                let target = if file.after.is_some() {
                    &mut file.after
                } else {
                    &mut file.before
                };
                let bytes = target.as_mut().expect("text under a side");
                bytes.extend_from_slice(line.as_bytes());
                bytes.push(b'\n');
            }
        }
    }
    let _ = side;
    ReadCase {
        expect,
        false_positives,
        change: ChangeSet { files },
    }
}

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

#[test]
fn the_labelled_corpus_misses_no_gate() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    assert!(
        !protected.areas.is_empty(),
        "the project's protected-area map"
    );
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gates");
    fs::create_dir_all(&dir).unwrap();
    let cases = corpus();
    assert!(cases.len() >= 40, "{} cases", cases.len());
    let mut missed = Vec::new();
    let mut unlisted = Vec::new();
    let mut report = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let file = dir.join(format!("{:02}-{}.case", i + 1, case.name));
        fs::write(&file, write_case(case)).unwrap();
        let read = read_case(&fs::read_to_string(&file).unwrap());
        let got: Vec<String> = required_gates(&read.change, &protected)
            .into_iter()
            .map(|g| g.id)
            .collect();
        for want in &read.expect {
            if !got.contains(want) {
                missed.push(format!("{}: {want}", case.name));
            }
        }
        let extra: Vec<&String> = got.iter().filter(|g| !read.expect.contains(g)).collect();
        for e in &extra {
            if !read.false_positives.contains(e) {
                unlisted.push(format!("{}: {e}", case.name));
            }
        }
        report.push(format!(
            "{:02} {:<22} expect [{}] got [{}]",
            i + 1,
            case.name,
            read.expect.join(" "),
            got.join(" ")
        ));
    }
    println!("{}", report.join("\n"));
    assert!(missed.is_empty(), "missed gates: {missed:#?}");
    assert!(
        unlisted.is_empty(),
        "false positives not listed: {unlisted:#?}"
    );
    // The listed false positives are the only ones.
    let listed: usize = cases.iter().map(|c| c.false_positives.len()).sum();
    assert_eq!(
        listed, 4,
        "private-module, data-file-is-not-rust, deny-in-src and nested-lock are the known false \
         positives"
    );
}

#[test]
fn gates_name_their_approvers_and_evidence() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    let change = ChangeSet {
        files: vec![
            FileChange {
                path: "engine/layers.ron".into(),
                before: Some(b"()".to_vec()),
                after: Some(b"(x)".to_vec()),
                oversized: false,
            },
            FileChange {
                path: LIB.into(),
                before: Some(BASE.as_bytes().to_vec()),
                after: Some(format!("{BASE}pub fn stop() {{}}\n").into_bytes()),
                oversized: false,
            },
        ],
    };
    let gates = required_gates(&change, &protected);
    let ids: Vec<&str> = gates.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["protected:engine/layers.ron", "public_api:euc_spin"]);
    assert_eq!(gates[0].approvers, ["architect"]);
    assert_eq!(gates[0].paths, ["engine/layers.ron"]);
    assert_eq!(gates[1].approvers, ["architect"]);
    assert_eq!(gates[1].evidence, ["+ crate::fn stop ()"]);
    let json = serde_json::to_value(&gates[1]).unwrap();
    assert_eq!(json["kind"], "public_api");
    assert!(required_gates(&ChangeSet::default(), &protected).is_empty());
}

/// AGENT-18: deeply nested source does not overflow the stack, and is line scanned.
#[test]
fn deep_nesting_is_line_scanned_not_parsed() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    let deep = format!(
        "fn f() {{ {}{} }}\n",
        "(".repeat(200_000),
        ")".repeat(200_000)
    );
    let change = ChangeSet {
        files: vec![FileChange {
            path: LIB.into(),
            before: Some(deep.clone().into_bytes()),
            after: Some(
                format!("{deep}fn g() {{ unsafe {{ core::hint::unreachable_unchecked() }} }}\n")
                    .into_bytes(),
            ),
            oversized: false,
        }],
    };
    // Run on a small stack: the parse would need far more.
    let ids = std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(move || {
            required_gates(&change, &protected)
                .into_iter()
                .map(|g| g.id)
                .collect::<Vec<_>>()
        })
        .unwrap()
        .join()
        .expect("the gate engine overflowed its stack");
    assert!(ids.contains(&"unsafe".to_string()), "{ids:?}");
}

/// AGENT-20: a source too deep to parse is line scanned, and the line scan fails closed whatever
/// its lines say (`concat!`, `env!`, a `cfg_attr` over several lines, a path into another crate):
/// every changed file in the change that is not `.rs` is scanned as Rust.
#[test]
fn a_line_scanned_include_it_cannot_resolve_fails_closed() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    let deep = format!(
        "fn f() {{ {}{} }}\n",
        "(".repeat(200_000),
        ")".repeat(200_000)
    );
    let unsafe_txt = "pub fn a() {\n    unsafe { core::hint::unreachable_unchecked() }\n}\n";
    for (line, target) in [
        (
            "include!(concat!(\"../gen/\", \"table.in\"));\n",
            "engine/crates/gameplay/euc_spin/gen/table.in",
        ),
        (
            "#[cfg_attr(unix, path = \"../gen/table.in\")]\nmod table;\n",
            "engine/crates/gameplay/euc_spin/gen/table.in",
        ),
        (
            "include!(env!(\"PAYLOAD\"));\n",
            "engine/crates/gameplay/euc_spin/src/payload.in",
        ),
        (
            "#[cfg_attr(\n    unix, path = \"payload.in\")]\nmod payload;\n",
            "engine/crates/gameplay/euc_spin/src/payload.in",
        ),
        (
            "#[cfg_attr(\n    unix,\n    path = \"payload.in\"\n)]\nmod payload;\n",
            "engine/crates/gameplay/euc_spin/src/payload.in",
        ),
        (
            "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../euc_other/src/payload.in\"));\n",
            "engine/crates/gameplay/euc_other/src/payload.in",
        ),
        (
            "include!(env!(\"PAYLOAD\"));\n",
            "engine/content/payload.in",
        ),
    ] {
        let lib = format!("{line}{deep}");
        let change = ChangeSet {
            files: vec![
                FileChange {
                    path: LIB.into(),
                    before: Some(lib.clone().into_bytes()),
                    after: Some(format!("{lib}fn helper() {{}}\n").into_bytes()),
                    oversized: false,
                },
                FileChange {
                    path: target.into(),
                    before: Some(b"pub fn a() {}\n".to_vec()),
                    after: Some(unsafe_txt.as_bytes().to_vec()),
                    oversized: false,
                },
            ],
        };
        let protected = protected.clone();
        let ids = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(move || {
                required_gates(&change, &protected)
                    .into_iter()
                    .map(|g| g.id)
                    .collect::<Vec<_>>()
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(ids.contains(&"unsafe".to_string()), "{line}: {ids:?}");
    }
}

/// AGENT-18: a file over the scan limit is not read, and raises every gate its kind could.
#[test]
fn an_oversized_file_raises_its_gates_unread() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    let change = ChangeSet {
        files: vec![
            FileChange {
                path: LIB.into(),
                oversized: true,
                ..FileChange::default()
            },
            FileChange {
                path: "engine/Cargo.lock".into(),
                oversized: true,
                ..FileChange::default()
            },
        ],
    };
    let gates = required_gates(&change, &protected);
    let ids: Vec<&str> = gates.iter().map(|g| g.id.as_str()).collect();
    for want in ["public_api:euc_spin", "unsafe", "security", "dependency"] {
        assert!(ids.contains(&want), "{want}: {ids:?}");
    }
    assert!(gates
        .iter()
        .all(|g| g.evidence.iter().any(|e| e.contains("not read"))));
    const { assert!(euc_agents::SCAN_MAX_BYTES >= 1 << 20) };
}

/// AGENT-18: equal gates over a different diff have a different digest.
#[test]
fn the_digest_tells_diffs_with_equal_gates_apart() {
    let change = |after: &str| ChangeSet {
        files: vec![FileChange {
            path: LIB.into(),
            before: Some(BASE.as_bytes().to_vec()),
            after: Some(after.as_bytes().to_vec()),
            oversized: false,
        }],
    };
    let protected = ProtectedAreas::load(&project()).unwrap();
    let (a, b) = (
        change(&BASE.replace("2.0", "3.0")),
        change(&BASE.replace("2.0", "4.0")),
    );
    assert_eq!(
        required_gates(&a, &protected),
        required_gates(&b, &protected)
    );
    assert_ne!(euc_agents::change_digest(&a), euc_agents::change_digest(&b));
    assert_eq!(
        euc_agents::change_digest(&a),
        euc_agents::change_digest(&a.clone())
    );
}

/// AGENT-21: an oversized file that is not `.rs` in a crate's folder may be Rust an include the
/// parser cannot see names, so it raises the crate's gates unread; one outside every crate (a
/// content asset) does not.
#[test]
fn an_oversized_unclaimed_file_in_a_crate_fails_closed() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    let gates = |path: &str| -> Vec<String> {
        let change = ChangeSet {
            files: vec![FileChange {
                path: path.into(),
                oversized: true,
                ..FileChange::default()
            }],
        };
        required_gates(&change, &protected)
            .into_iter()
            .map(|g| g.id)
            .collect()
    };
    let in_crate = gates("engine/crates/gameplay/euc_spin/src/table.in");
    assert!(in_crate.contains(&"unsafe".to_string()), "{in_crate:?}");
    assert!(
        in_crate.contains(&"public_api:euc_spin".to_string()),
        "{in_crate:?}"
    );
    // Beside `Cargo.toml` (reachable through `env!("CARGO_MANIFEST_DIR")`) and outside every
    // crate, it fails closed too: the ruling names no exception for assets.
    for path in [
        "engine/crates/gameplay/euc_spin/x.in",
        "engine/content/textures/big.png",
    ] {
        let got = gates(path);
        assert!(got.contains(&"unsafe".to_string()), "{path}: {got:?}");
        assert!(got.contains(&"security".to_string()), "{path}: {got:?}");
    }
    // A known kind too: unread, it cannot be token scanned (AGENT-22).
    for path in [
        "docs/game-engine/notes.md",
        "engine/Cargo.lock",
        "engine/crates/gameplay/euc_spin/README.md",
    ] {
        let got = gates(path);
        assert!(got.contains(&"unsafe".to_string()), "{path}: {got:?}");
    }
    // Only outside a crate's source folders, and a workspace file only at a workspace root
    // (AGENT-22).
    let nested = gates("engine/crates/gameplay/euc_spin/Cargo.lock");
    assert!(nested.contains(&"unsafe".to_string()), "{nested:?}");
    for path in [
        "engine/crates/gameplay/euc_spin/src/notes.md",
        "engine/crates/gameplay/euc_spin/src/x/Cargo.toml",
    ] {
        let got = gates(path);
        assert!(got.contains(&"unsafe".to_string()), "{path}: {got:?}");
        assert!(got.contains(&"security".to_string()), "{path}: {got:?}");
    }
}

/// Every tracked workspace file (a lock, `deny.toml`, `rust-toolchain.toml`) is in a folder
/// `WORKSPACE_ROOTS` lists, so the list the gates exempt is the list the repository keeps
/// (AGENT-22). Adding a workspace elsewhere fails here until it is listed.
#[test]
fn workspace_files_live_only_at_the_listed_roots() {
    // Tracked files only: a test's scratch workspace writes an ignored lock beside its
    // fixture (xtask's clock_read), and that is not a file the repository keeps.
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(project())
        .args(["ls-files", "-z"])
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git ls-files failed");
    let found: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .split('\0')
        .filter(|path| {
            let name = &path[path.rfind('/').map_or(0, |i| i + 1)..];
            matches!(name, "Cargo.lock" | "deny.toml" | "rust-toolchain.toml")
        })
        .map(str::to_string)
        .collect();
    assert!(
        found.contains(&"engine/Cargo.lock".to_string()),
        "{found:?}"
    );
    for path in &found {
        let folder = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        assert!(
            euc_agents::WORKSPACE_ROOTS.contains(&folder),
            "{path} is not at a listed workspace root"
        );
    }
}

/// AGENT-16: every lock change raises the `dependency` gate, whether a manifest changes with it
/// or not, and wherever the lock is.
#[test]
fn a_lock_change_always_raises_the_dependency_gate() {
    let protected = ProtectedAreas::load(&project()).unwrap();
    let file = |path: &str, before: &str, after: &str| FileChange {
        path: path.into(),
        before: Some(before.as_bytes().to_vec()),
        after: Some(after.as_bytes().to_vec()),
        oversized: false,
    };
    let lock = |path: &str| {
        file(
            path,
            "version = 4\n",
            "version = 4\n\n[[package]]\nname = \"rand\"\nversion = \"0.9.1\"\n",
        )
    };
    let manifest = file(
        "engine/crates/gameplay/euc_spin/Cargo.toml",
        "[package]\nname = \"euc_spin\"\n\n[dependencies]\n",
        "[package]\nname = \"euc_spin\"\n\n[dependencies]\nrand = \"0.9\"\n",
    );
    for files in [
        vec![lock("engine/Cargo.lock")],
        vec![lock("engine/Cargo.lock"), manifest],
        vec![lock("Cargo.lock")],
        vec![lock("engine/fuzz/Cargo.lock")],
        vec![FileChange {
            after: None,
            ..lock("engine/Cargo.lock")
        }],
    ] {
        let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
        let gates = required_gates(&ChangeSet { files }, &protected);
        let dependency = gates
            .iter()
            .find(|g| g.id == "dependency")
            .unwrap_or_else(|| panic!("{paths:?}: {gates:?}"));
        assert!(
            dependency.approvers.iter().any(|o| o == "licence-owner"),
            "{paths:?}: {dependency:?}"
        );
    }
}
