//! `xtask check-server`: no `shared` or `server` crate may pull window, GPU, audio-device,
//! gamepad or editor-UI code, or a `client` or `tool` workspace crate, into its normal
//! dependency closure. No `shared`, `server` or `client` crate may pull an async runtime
//! ([`NO_ASYNC_RUNTIME`]; KERNEL-D8), but for the one path [`RUNTIME_EXCEPTIONS`] lets a client
//! take.
//!
//! It reads `cargo metadata` once and resolves features itself. A `shared` crate is checked as a
//! server links it: with no features of its own, so a default feature that exists for clients
//! (`euc_platform`'s `window`, `gamepads` and `gamepads-gilrs`, `euc_input`'s `devices`) is not
//! counted, while every feature a dependency edge asks for is. A `server` crate is a server build,
//! so it starts from its default features. An optional dependency is followed only when a feature
//! turns it on. Dev and build dependencies never reach a server binary, so they are skipped.
//! Target-specific dependencies are followed for every target, so a crate that is clean here is
//! clean on every platform. The browser builds ([`WEB_LEAN`]) are the exception: they resolve as
//! a wasm32 build does, without the edges only other targets ask for.
//!
//! Then it runs the presentation and async-runtime checks again, exactly, on the resolve of each
//! triple in `ci/release-matrix.ron` ([`check_release`], BUILD-18). The first pass stays: it
//! covers every native target, including ones that do not ship yet.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use euc_build::{ReleaseKind, ReleaseMatrix};
use serde_json::Value;

/// Packages a dedicated server must never link (README §7.1 rule 5: servers carry no window,
/// GPU, audio device, gamepad, screen reader or editor UI code). `accesskit` is the screen-reader
/// tree, behind euc_platform's client-only `accessibility` feature (UI-12). `sys-locale` reads the
/// player's languages, behind its `window` feature (UI-36).
pub const FORBIDDEN: &[&str] = &[
    "winit",
    "wgpu",
    "cpal",
    "gilrs",
    "egui",
    "sdl3-sys",
    "arboard",
    "accesskit",
    "sys-locale",
];

/// Async runtimes. A game client or dedicated server runs its work on the kernel's job system,
/// so no `shared`, `server` or `client` crate may link one: a second thread pool would compete
/// with the kernel's workers (KERNEL-D8; ONLN-01 in reviews/p3b-crates-tran04-decision.md). Only
/// `tool` and `service` crates may (the services from ONLN-02). The check of every native target
/// leaves out edges only WebAssembly targets ask for (`target_arch` wasm32/wasm64,
/// `target_family = "wasm"`, `target_os = "emscripten"`, alone or as a direct term of `all`):
/// winit's and wgpu's web backends would otherwise trip it. No edge is left out on the resolve of
/// a triple that ships, the browser's included ([`check_release`], BUILD-18), and the browser
/// builds ([`WEB_BUILDS`]) are checked with their own features (BUILD-31).
///
/// `async-io` is the reactor `async-executor` runs on, and `zruntime` zbus 6's own runtime. One
/// path is let through, for clients only: [`RUNTIME_EXCEPTIONS`].
pub const NO_ASYNC_RUNTIME: &[&str] = &[
    "tokio",
    "async-std",
    "smol",
    "async-executor",
    "async-io",
    "zruntime",
];

/// A runtime a `client` crate may link, as long as every path to it goes through one package.
pub struct RuntimeException {
    /// The runtime, one of [`NO_ASYNC_RUNTIME`].
    pub runtime: &'static str,
    /// The package every path to it must go through.
    pub only_through: &'static str,
}

/// The exceptions to [`NO_ASYNC_RUNTIME`], each a person's decision. AccessKit's Linux adapter
/// talks to Orca over D-Bus on threads of its own that sleep while no screen reader is in use
/// (UI-28; Ollie, 2026-12-23, reviews/ui28-ruling.md). Clients only: `shared` and `server` crates
/// get none, and neither does `tokio`. `zruntime` is not covered either: an AccessKit that moves
/// to it needs a new decision, so do not add it here with an upgrade.
pub const RUNTIME_EXCEPTIONS: &[RuntimeException] = &[
    RuntimeException {
        runtime: "async-executor",
        only_through: "accesskit_unix",
    },
    RuntimeException {
        runtime: "async-io",
        only_through: "accesskit_unix",
    },
];

/// The browser's target. Its dependency tree is `cargo metadata --filter-platform` for it
/// ([`web_metadata`]): Cargo keeps the edges only it asks for and drops the ones it does not.
pub const WEB_TARGET: &str = "wasm32-unknown-unknown";

/// TLS a browser build must not link: the page does TLS for `fetch` and WebTransport, so a
/// browser build carries no TLS stack, certificate verifier or root store of its own (BUILD-31).
/// `deny.toml`'s `webpki-root-certs` exception rests on this. `ring` is not here: the
/// transport's packet AEAD reaches it through `euc_tls`'s `aead` on wasm32 too (TRAN-34).
/// `ml-kem` is here because it lives only inside `euc_tls`'s TLS key exchange (TRAN-48;
/// reviews/tran48-ruling.md): a browser build that links it has pulled in TLS, and the browser's
/// own TLS gets post-quantum protection from the gateway's hybrid instead.
pub const NO_WEB_TLS: &[&str] = &[
    "rustls",
    "rustls-platform-verifier",
    "webpki-root-certs",
    "ml-kem",
];

/// Browser builds: a workspace crate built for [`WEB_TARGET`] with no default features and the
/// listed ones, which must link no TLS ([`NO_WEB_TLS`]) and no async runtime
/// ([`NO_ASYNC_RUNTIME`]). The 2D client, the 3D client with `online`, and the client with every
/// default feature but `https` (TLS through `euc_telemetry`) and `opus` (libopus has no wasm32
/// build; AUD-20), so `net` too (KERN-39). These are resolves: `online` and `net` link the UDP
/// transport, which compiles for wasm32 only once TRAN-34 lands (`docs/games.md`).
pub const WEB_BUILDS: &[(&str, &[&str])] = &[
    ("euc_client", &[]),
    ("euc_client", &["world", "online"]),
    ("euc_client", &["world", "online", "net"]),
];

/// Lean builds: a workspace crate built with no default features, and the packages that build
/// must not link. A 2D client links the canvas, the UI, input, sound and settings, and none of
/// the 3D world stack (KERN-16), no post stack (the settings' post-rule locks are behind its
/// `post` feature, which `world` turns on) and no TLS (telemetry's HTTPS upload is the client's
/// `https` feature; KERN-19), and no online SDK (profile roaming is its `online` feature; SET-05).
/// Telemetry's network reporters take plain numbers: neither telemetry nor the client without
/// default features links a networking crate through it. Only telemetry's `net` feature adds the
/// adapters from transport and netcode and the host drivers (TELE-04, TELE-23); the client's
/// default `net` feature (its networked loop) turns it on. The dedicated-server host is its own
/// `server` crate, `euc_server` (KERN-38). Neither links
/// `rustc-demangle`, which only the packer's `tools` build uses to name symbols (TELE-06; std
/// carries its own demangler, which is not a Cargo package), nor `gimli`, which only
/// diagnostics' and telemetry's `debuginfo` features use to read file and line at ingest
/// (TELE-20; std's backtrace carries its own copy, which is not a Cargo package).
/// Neither the client nor the cook
/// links libopus without default features (AUD-12), or the mesh and scene importers and the
/// collider cook (KERN-18), and the cook links no image codec without them (APIPE-37). The renderer reads cooked records from `euc_asset_format` and links
/// the pipeline only under `tools`, so its own row keeps the cook out of its normal build, and
/// the format crate's row keeps it free of cook and importer code (APIPE-21).
pub const LEAN: &[(&str, &[&str])] = &[
    // A server with no online services links none (ONLN-34).
    ("euc_direct_join", &["euc_online", "euc_online_svc"]),
    // A server passes voice on and never decodes it (ONLN-33).
    (
        "euc_voice",
        &["opus", "opusic-sys", "euc_audio", "euc_voice_client"],
    ),
    (
        "euc_client",
        &[
            "euc_char_render",
            "euc_env_render",
            "euc_geometry",
            "euc_lighting",
            "euc_materials",
            "euc_physics",
            "euc_vfx",
            "euc_weather",
            "rapier3d",
            "opus",
            "opusic-sys",
            "euc_physics_cook",
            "gltf",
            "meshopt",
            "parry3d",
            "ufbx",
            "euc_post",
            "euc_tls",
            "rustls",
            "ring",
            "euc_online",
            "euc_transport",
            "euc_netcode",
            "euc_replication",
            "rustc-demangle",
            "gimli",
        ],
    ),
    (
        "euc_telemetry",
        &[
            "euc_transport",
            "euc_netcode",
            "euc_replication",
            "euc_online",
            "euc_physics",
            "rustc-demangle",
            "gimli",
        ],
    ),
    (
        "euc_asset_pipeline",
        &[
            // The remote shared caches and their TLS stack are a cook-machine concern
            // (APIPE-22): a lean build of the pipeline links neither.
            "euc_ddc_remote",
            "rustls",
            "opus",
            "opusic-sys",
            "euc_physics_cook",
            "gltf",
            "meshopt",
            "parry3d",
            "ufbx",
            "image",
            "png",
            "exr",
            "ktx2",
            "zune-jpeg",
        ],
    ),
    (
        "euc_asset_format",
        &[
            "euc_asset_pipeline",
            "euc_asset_db",
            "euc_io",
            "image",
            "png",
            "exr",
            "ktx2",
            "zstd-sys",
            "gltf",
            "meshopt",
            "ufbx",
            "parry3d",
            "opus",
            "opusic-sys",
        ],
    ),
    (
        "euc_renderer",
        &[
            "euc_asset_pipeline",
            "euc_physics_cook",
            "gltf",
            "meshopt",
            "parry3d",
            "ufbx",
            "opus",
            "opusic-sys",
        ],
    ),
    // Replicated voxel edits link the data crate and replication, never the voxel renderer or
    // its GPU stack, so a dedicated server builds them (VOX-08d; reviews/p4m-b16-vox08-plan-ruling.md
    // V20).
    (
        "euc_voxel_net",
        &[
            "euc_voxel",
            "euc_renderer",
            "euc_rhi",
            "euc_materials",
            "wgpu",
        ],
    ),
    // What a 2D top-down game builds on besides the client: top-down movement and the tilemap
    // link no 3D world and no Opus (KERN-16, AUD-12). Regression guards: the 2D starter lives in
    // its own repository and is proved by its own checks, not by these rows (MCP-18).
    (
        "euc_gameplay_topdown",
        &[
            "euc_char_render",
            "euc_env_render",
            "euc_geometry",
            "euc_lighting",
            "euc_materials",
            "euc_physics",
            "euc_vfx",
            "euc_weather",
            "rapier3d",
            "opus",
            "opusic-sys",
        ],
    ),
    (
        "euc_tilemap",
        &[
            "euc_char_render",
            "euc_env_render",
            "euc_geometry",
            "euc_lighting",
            "euc_materials",
            "euc_physics",
            "euc_vfx",
            "euc_weather",
            "rapier3d",
            "opus",
            "opusic-sys",
        ],
    ),
];

/// The source-format importers and mesh tools, which a browser build must not link: it reads
/// its cooked package (APIPE-37).
const IMPORTERS: &[&str] = &[
    "image",
    "png",
    "exr",
    "ktx2",
    "zune-jpeg",
    "gltf",
    "ufbx",
    "meshopt",
    "euc_physics_cook",
    "euc_geometry_build",
];

/// Browser builds: a workspace crate built for wasm32 with no default features and the listed
/// features, and the packages that build must not link. Unlike [`LEAN`], edges only other
/// targets ask for ([`native_only_target`]) are left out, as a wasm32 build leaves them out:
/// the 2D client and the 3D one link no importer (APIPE-37).
pub const WEB_LEAN: &[(&str, &[&str], &[&str])] = &[
    ("euc_client", &[], IMPORTERS),
    ("euc_client", &["world"], IMPORTERS),
    // The browser net client (KERN-45): WebTransport through js-sys, no TLS, no runtime.
    ("euc_client", &["net"], IMPORTERS),
    // Dialogue, missions and challenges: vehicles come with the `race` feature only (GAME-74). Not
    // a [`LEAN`] row, which refuses the dev-dependency on itself that builds this crate's tests;
    // neither package is one that only other targets ask for.
    ("euc_narrative", &[], &["euc_vehicles", "euc_env_water"]),
];

/// Server builds of a shared crate with features a dedicated server turns on, which
/// [`check_metadata`] does not see: it checks a shared crate with no features of its own. Each is
/// built with no default features and the listed ones, for every target, and must link nothing in
/// [`FORBIDDEN`] or [`NO_ASYNC_RUNTIME`]. Telemetry's `net` closure (transport, netcode) is
/// linked by a dedicated server that runs its own endpoint (reviews/p4m-pr932-review-sec.md L1).
/// The dedicated-server host, `euc_server` (KERN-38), is a `server` crate, so its default build
/// (with `https`) is checked by [`check_metadata`] and the async-runtime check; its row here
/// checks it without TLS.
pub const SERVER_BUILDS: &[(&str, &[&str])] = &[
    ("euc_telemetry", &["net"]),
    ("euc_telemetry", &["net", "https"]),
    ("euc_server", &[]),
    ("euc_server", &["hosted-steam"]),
];

/// Checks each build in `rules` ([`SERVER_BUILDS`]): the crate with no default features and the
/// listed ones links nothing in `forbidden`. A listed feature the crate does not have is an
/// error. `Ok` carries the number of builds checked; `Err` lists one line per problem, with its
/// path.
pub fn check_server_builds(
    json: &Value,
    rules: &[(&str, &[&str])],
    forbidden: &[&str],
) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    for (crate_name, features) in rules {
        let root = meta
            .members
            .iter()
            .find(|id| meta.packages[*id].name == *crate_name)
            .ok_or_else(|| format!("{crate_name} is not a workspace crate"))?;
        let missing: Vec<&&str> = features
            .iter()
            .filter(|f| !meta.packages[root].features.contains_key(**f))
            .collect();
        if !missing.is_empty() {
            for feature in missing {
                errors.push(format!("{crate_name} has no feature \"{feature}\""));
            }
            continue;
        }
        let on = features.iter().map(|f| f.to_string()).collect();
        let parents = meta.walk(root, on, false, Platforms::All, &[]).0;
        for found in parents.keys() {
            let target = &meta.packages[found];
            if found != root && forbidden.contains(&target.name.as_str()) {
                errors.push(format!(
                    "{crate_name} as a server builds it (no default features but {}) links {}: {}",
                    features.join(", "),
                    target.name,
                    meta.path(&parents, found).join(" -> ")
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(rules.len())
    } else {
        Err(errors.join("\n"))
    }
}

/// Features of shared crates that only a client may turn on: (crate, feature). They link no
/// forbidden package, so [`FORBIDDEN`] cannot see them. `steam` opens the store's library
/// (PLAT-46) for a player; a dedicated server turns on `steam-server` (PLAT-54).
const CLIENT_FEATURES: &[(&str, &str)] = &[("euc_platform", "steam")];

/// Runs `cargo metadata` in the workspace and checks every shared and server crate, then the
/// lean and browser builds, then the async-runtime rule. `Ok` carries the number of shared and
/// server crates, of lean and browser builds, and of shared, server and client crates checked
/// for a runtime.
pub fn check_server(root: &Path) -> Result<(usize, usize, usize), String> {
    let json = metadata(root)?;
    let servers = check_metadata(&json);
    let server_forbidden: Vec<&str> = FORBIDDEN.iter().chain(NO_ASYNC_RUNTIME).copied().collect();
    let lean = match (
        check_lean(&json, LEAN),
        check_web_lean(&json, WEB_LEAN),
        check_unfinished(&json, UNFINISHED),
        check_server_builds(&json, SERVER_BUILDS, &server_forbidden),
    ) {
        (Ok(lean), Ok(web), Ok(unfinished), Ok(builds)) => Ok(lean + web + unfinished + builds),
        (lean, web, unfinished, builds) => {
            Err([lean.err(), web.err(), unfinished.err(), builds.err()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n"))
        }
    };
    let runtime = check_async_runtime(&json, NO_ASYNC_RUNTIME);
    match (servers, lean, runtime) {
        (Ok(servers), Ok(lean), Ok(runtime)) => Ok((servers, lean, runtime)),
        (servers, lean, runtime) => Err([servers.err(), lean.err(), runtime.err()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// Checks every triple in `ci/release-matrix.ron` on its own resolve ([`target_metadata`],
/// BUILD-18), an exact second pass beside [`check_server`]'s over every native target. The Web
/// row's wasm32 is checked like any other, but for [`SERVER_BUILDS`]: no server is built for it.
/// `Ok` carries the number of triples checked.
pub fn check_release(root: &Path) -> Result<usize, String> {
    let matrix = ReleaseMatrix::load(root)?;
    let native = matrix.triples(&[ReleaseKind::Client, ReleaseKind::Server]);
    let web = matrix.triples(&[ReleaseKind::Web]);
    if native.is_empty() {
        return Err(format!(
            "{} lists no Client or Server triple",
            euc_build::RELEASE_MATRIX
        ));
    }
    let mut errors = Vec::new();
    let builds = native.iter().map(|triple| (*triple, SERVER_BUILDS));
    let web = web.iter().map(|triple| (*triple, &[][..]));
    let mut checked = 0;
    for (triple, builds) in builds.chain(web) {
        checked += 1;
        let result =
            target_metadata(root, triple).and_then(|json| check_triple(&json, triple, builds));
        errors.extend(result.err());
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors.join("\n"))
    }
}

/// Runs the server and async-runtime checks, and those of the server builds in `builds`, on
/// `json`, the resolve of `triple` ([`target_metadata`]). Every edge in it is followed, with no
/// exemption for WebAssembly. `Ok` carries the number of shared, server and client crates checked
/// for a runtime; `Err` lists one line per problem, each naming the triple.
fn check_triple(json: &Value, triple: &str, builds: &[(&str, &[&str])]) -> Result<usize, String> {
    let forbidden: Vec<&str> = FORBIDDEN.iter().chain(NO_ASYNC_RUNTIME).copied().collect();
    let servers = check_metadata(json);
    let builds = check_server_builds(json, builds, &forbidden);
    let runtime = async_runtime_on(json, NO_ASYNC_RUNTIME, Platforms::All);
    match (servers, builds, runtime) {
        (Ok(_), Ok(_), Ok(runtime)) => Ok(runtime),
        (servers, builds, runtime) => Err([servers.err(), builds.err(), runtime.err()]
            .iter()
            .flatten()
            .flat_map(|err| err.lines())
            .map(|line| format!("for {triple}: {line}"))
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// Features that hold unfinished code no shipped build may turn on, by crate: only the crate's own
/// tests do, through a dev-dependency on itself. Empty until the next gate: `euc_voxel_net`'s
/// feature held the voxel server and follow from VOX-08d until VOX-08e added catch-up and removed
/// it (reviews/p4m-b17-vox08e-plan-ruling.md E7). The check and its tests stay for that gate.
pub const UNFINISHED: &[(&str, &str)] = &[];

/// Checks that no workspace crate's normal build, with its default features, turns on any
/// feature in `rules`: the crate's own default features do not hold it, and no crate that links
/// it asks for it through a normal dependency. A crate's dev-dependencies do not count; they
/// build only its tests. `Ok` carries the number of rules checked; `Err` lists one line per
/// build that turns one on, with its path.
pub fn check_unfinished(json: &Value, rules: &[(&str, &str)]) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    for (crate_name, feature) in rules {
        let Some(owner) = meta
            .members
            .iter()
            .find(|id| meta.packages[*id].name == *crate_name)
        else {
            return Err(format!("{crate_name} is not a workspace crate"));
        };
        if !meta.packages[owner].features.contains_key(*feature) {
            errors.push(format!("{crate_name} has no feature \"{feature}\""));
            continue;
        }
        // Any crate that names the feature, default or not, in a dependency entry or its own
        // feature table (reviews/p4m-b16d-pr864-review.md C2): a build with that crate's
        // non-default feature on would ship the unfinished code. The owner's dev-dependency on
        // itself is the one allowed edge.
        let owner_package = &meta.packages[owner];
        let unfinished = |requested: &str| {
            feature_closure(owner_package, &BTreeSet::from([requested.to_string()]))
                .contains(*feature)
        };
        for member in &meta.members {
            let package = &meta.packages[member];
            let mut keys = Vec::new();
            for dep in package.deps.iter().filter(|d| d.package == *crate_name) {
                keys.push(dep.key.as_str());
                if member == owner && dep.dev {
                    continue;
                }
                for requested in dep.features.iter().filter(|f| unfinished(f)) {
                    errors.push(format!(
                        "{} names {crate_name}'s unfinished \"{feature}\" in its {}dependency \
                         on it (features = [\"{requested}\"])",
                        package.name,
                        if dep.dev { "dev-" } else { "" }
                    ));
                }
            }
            for (name, entries) in &package.features {
                for entry in entries {
                    let Some((key, requested)) = entry.split_once('/') else {
                        continue;
                    };
                    let key = key.strip_suffix('?').unwrap_or(key);
                    if keys.contains(&key) && unfinished(requested) {
                        errors.push(format!(
                            "{} feature \"{name}\" names {crate_name}'s unfinished \
                             \"{feature}\": \"{entry}\"",
                            package.name
                        ));
                    }
                }
            }
        }
        for member in &meta.members {
            let package = &meta.packages[member];
            let defaults = if package.features.contains_key("default") {
                BTreeSet::from(["default".to_string()])
            } else {
                BTreeSet::new()
            };
            let (parents, enabled) = meta.walk(member, defaults, false, Platforms::All, &[]);
            if !parents.contains_key(owner) {
                continue;
            }
            if feature_closure(&meta.packages[owner], &enabled[owner]).contains(*feature) {
                let mut path = meta.path(&parents, owner);
                if path.len() == 1 {
                    path.push("(its default features)".to_string());
                }
                errors.push(format!(
                    "{} turns on {crate_name}'s unfinished \"{feature}\": {}",
                    package.name,
                    path.join(" -> ")
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(rules.len())
    } else {
        Err(errors.join("\n"))
    }
}

/// The features `requested` turns on in `package`, its own feature table followed.
fn feature_closure(package: &Package, requested: &BTreeSet<String>) -> BTreeSet<String> {
    let mut on = BTreeSet::new();
    let mut stack: Vec<String> = requested.iter().cloned().collect();
    while let Some(feature) = stack.pop() {
        if !on.insert(feature.clone()) {
            continue;
        }
        for entry in package.features.get(&feature).into_iter().flatten() {
            if !entry.contains('/') && !entry.starts_with("dep:") {
                stack.push(entry.clone());
            }
        }
    }
    on
}

/// Checks that each crate in `rules`, built with no default features, links none of its listed
/// packages, and that its own dev-dependencies turn on none of its features: `--all-targets`
/// builds them too, and Cargo unifies what they ask for into the crate, so a dev-dependency
/// back onto it with its defaults would make every no-default-features check a full build.
/// `Ok` carries the number of rules checked; `Err` lists one line per problem, with its path.
pub fn check_lean(json: &Value, rules: &[(&str, &[&str])]) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    for (crate_name, forbidden) in rules {
        let root = meta
            .members
            .iter()
            .find(|id| meta.packages[*id].name == *crate_name)
            .ok_or_else(|| format!("{crate_name} is not a workspace crate"))?;
        let parents = meta.closure(root, BTreeSet::new());
        for found in parents.keys() {
            let target = &meta.packages[found];
            if found != root && forbidden.contains(&target.name.as_str()) {
                errors.push(format!(
                    "{crate_name} without default features links {}: {}",
                    target.name,
                    meta.path(&parents, found).join(" -> ")
                ));
            }
        }
        let (parents, enabled) = meta.closure_with_dev(root);
        for (id, package) in parents.keys().map(|id| (id, &meta.packages[id])) {
            let edges = meta.active_edges(id, package, &enabled[id], id == root, Platforms::All);
            for (target, features) in edges {
                // A feature that turns on nothing (`test-scene = []`) cannot widen the build, so
                // only features that enable a dependency or another feature count (APIPE-21).
                let widening: Vec<&String> = features
                    .iter()
                    .filter(|f| {
                        meta.packages[root]
                            .features
                            .get(*f)
                            .is_some_and(|on| !on.is_empty())
                    })
                    .collect();
                if target == *root && !widening.is_empty() {
                    let features: Vec<String> =
                        widening.iter().map(|f| format!("\"{f}\"")).collect();
                    let mut path = meta.path(&parents, id);
                    path.push(crate_name.to_string());
                    errors.push(format!(
                        "{crate_name} without default features has {} turned on by a \
                         dev-dependency: {}",
                        features.join(", "),
                        path.join(" -> ")
                    ));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(rules.len())
    } else {
        Err(errors.join("\n"))
    }
}

/// Checks that each crate in `rules`, built for wasm32 with no default features and its listed
/// features, links none of its listed packages. Edges only other targets ask for are left out.
/// `Ok` carries the number of rules checked; `Err` lists one line per problem, with its path.
pub fn check_web_lean(json: &Value, rules: &[(&str, &[&str], &[&str])]) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    for (crate_name, features, forbidden) in rules {
        let root = meta
            .members
            .iter()
            .find(|id| meta.packages[*id].name == *crate_name)
            .ok_or_else(|| format!("{crate_name} is not a workspace crate"))?;
        let on = features.iter().map(|f| f.to_string()).collect();
        let parents = meta.walk(root, on, false, Platforms::Wasm, &[]).0;
        let build = if features.is_empty() {
            "no default features".to_string()
        } else {
            format!("no default features but {}", features.join(", "))
        };
        for found in parents.keys() {
            let target = &meta.packages[found];
            if found != root && forbidden.contains(&target.name.as_str()) {
                errors.push(format!(
                    "{crate_name} for wasm32 with {build} links {}: {}",
                    target.name,
                    meta.path(&parents, found).join(" -> ")
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(rules.len())
    } else {
        Err(errors.join("\n"))
    }
}

/// `cargo metadata --no-deps --offline`: the workspace members as their manifests declare them,
/// with no network and no resolve (BUILD-23). The manifest cross-check test and
/// `test-no-default` (BUILD-34) read it.
pub fn local_metadata(root: &Path) -> Result<Value, String> {
    metadata_with(root, &["--no-deps", "--offline"])
}

/// The parsed `cargo metadata` document of the workspace at `root`.
pub fn metadata(root: &Path) -> Result<Value, String> {
    metadata_with(root, &[])
}

fn metadata_with(root: &Path, extra: &[&str]) -> Result<Value, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args(["metadata", "--format-version", "1"])
        .args(extra)
        .current_dir(root)
        .output()
        .map_err(|err| format!("cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|err| format!("cargo metadata output: {err}"))
}

/// Every workspace crate a build of `package` with `features` (and its default features unless
/// `no_default_features`) links, the crate itself included, each with its `side` ("" when it
/// declares none). For BUILD-07's shipping check.
pub fn closure_sides(
    json: &Value,
    package: &str,
    features: &[String],
    no_default_features: bool,
) -> Result<Vec<(String, String)>, String> {
    let meta = Metadata::parse(json)?;
    let root = meta
        .members
        .iter()
        .find(|id| meta.packages[*id].name == package)
        .ok_or_else(|| format!("{package} is not a workspace crate"))?;
    let mut roots: BTreeSet<String> = features
        .iter()
        .filter_map(|f| match f.split_once('/') {
            Some((krate, name)) if krate == package => Some(name.to_string()),
            Some(_) => None,
            None => Some(f.clone()),
        })
        .collect();
    if !no_default_features {
        roots.insert("default".into());
    }
    Ok(meta
        .closure(root, roots)
        .keys()
        .filter(|id| meta.members.contains(id))
        .map(|id| {
            let package = &meta.packages[id];
            (
                package.name.clone(),
                package.side.clone().unwrap_or_default(),
            )
        })
        .collect())
}

/// The browser build's dependency tree: [`target_metadata`] for [`WEB_TARGET`].
pub fn web_metadata(root: &Path) -> Result<Value, String> {
    target_metadata(root, WEB_TARGET)
}

/// `cargo metadata --filter-platform <triple>` of the workspace at `root`, made the triple's
/// resolve by [`target_resolve`]: the dependency tree a build for `triple` has, as `cargo tree
/// --target <triple> -e normal` prints it.
pub fn target_metadata(root: &Path, triple: &str) -> Result<Value, String> {
    target_resolve(
        metadata_with(root, &["--filter-platform", triple])?,
        root,
        triple,
    )
}

/// [`target_resolve`] for [`WEB_TARGET`].
pub fn web_resolve(json: Value, dir: &Path) -> Result<Value, String> {
    target_resolve(json, dir, WEB_TARGET)
}

/// Drops from `json` every dependency declaration whose `target` does not hold on `triple`,
/// with the target's cfgs from `rustc --print cfg` run in `dir` (so the toolchain file there
/// picks the compiler). `--filter-platform` alone is not enough: it drops an edge only when no
/// declaration of it holds, so a crate that takes `euc_tls` with `client` for native targets
/// and as a dev-dependency keeps the native declaration in the metadata.
fn target_resolve(json: Value, dir: &Path, triple: &str) -> Result<Value, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = std::process::Command::new(rustc)
        .args(["--print", "cfg", "--target", triple])
        .current_dir(dir)
        .output()
        .map_err(|err| format!("rustc --print cfg: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "rustc --print cfg --target {triple} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let cfgs = parse_cfgs(&String::from_utf8_lossy(&output.stdout));
    Ok(declared_for(json, triple, &cfgs))
}

/// A target's cfgs, as `rustc --print cfg` lists them: a name with a value or without.
type Cfgs = BTreeSet<(String, Option<String>)>;

fn parse_cfgs(text: &str) -> Cfgs {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| match line.split_once('=') {
            Some((name, value)) => (name.to_string(), Some(value.trim_matches('"').to_string())),
            None => (line.to_string(), None),
        })
        .collect()
}

/// `json` with each package's dependency declarations cut to those whose `target` holds for
/// `triple` with `cfgs`.
fn declared_for(mut json: Value, triple: &str, cfgs: &Cfgs) -> Value {
    for package in json
        .get_mut("packages")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(deps) = package
            .get_mut("dependencies")
            .and_then(Value::as_array_mut)
        {
            deps.retain(|dep| {
                dep.get("target")
                    .and_then(Value::as_str)
                    .is_none_or(|target| target_holds(target, triple, cfgs))
            });
        }
    }
    json
}

/// Whether a dependency's `target` (a triple, or `cfg(...)`) holds for `triple` with `cfgs`,
/// as Cargo decides it: a cfg the target does not set is false. A target that does not parse
/// counts as holding, so the check errs toward following the edge.
fn target_holds(target: &str, triple: &str, cfgs: &Cfgs) -> bool {
    let target = target.trim();
    let Some(expr) = target
        .strip_prefix("cfg(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return target == triple;
    };
    let tokens = cfg_tokens(expr);
    let mut at = 0;
    match cfg_eval(&tokens, &mut at, cfgs) {
        Some(holds) if at == tokens.len() => holds,
        _ => true,
    }
}

fn cfg_tokens(expr: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = expr.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '(' | ')' | ',' | '=' => tokens.push(c.to_string()),
            '"' => {
                let mut text = String::from('"');
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    text.push(c);
                }
                tokens.push(text);
            }
            c => {
                let mut name = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_alphanumeric() || next == '_' || next == '-' {
                        name.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(name);
            }
        }
    }
    tokens
}

/// One cfg predicate from `tokens[*at..]`: `name`, `name = "value"`, `all(..)`, `any(..)` or
/// `not(..)`. `None` when it does not parse.
fn cfg_eval(tokens: &[String], at: &mut usize, cfgs: &Cfgs) -> Option<bool> {
    let name = tokens.get(*at)?.clone();
    *at += 1;
    match tokens.get(*at).map(String::as_str) {
        Some("(") if matches!(name.as_str(), "all" | "any" | "not") => {
            *at += 1;
            let mut values = Vec::new();
            while tokens.get(*at).map(String::as_str) != Some(")") {
                values.push(cfg_eval(tokens, at, cfgs)?);
                if tokens.get(*at).map(String::as_str) == Some(",") {
                    *at += 1;
                }
            }
            *at += 1;
            match name.as_str() {
                "all" => Some(values.iter().all(|v| *v)),
                "any" => Some(values.iter().any(|v| *v)),
                _ if values.len() == 1 => Some(!values[0]),
                _ => None,
            }
        }
        Some("=") => {
            let value = tokens.get(*at + 1)?.strip_prefix('"')?.to_string();
            *at += 2;
            Some(cfgs.contains(&(name, Some(value))))
        }
        // The literals, which rustc's list of set cfgs does not hold.
        _ if name == "true" => Some(true),
        _ if name == "false" => Some(false),
        _ => Some(cfgs.contains(&(name, None))),
    }
}

/// Reads [`web_metadata`] once and checks every browser build in [`WEB_BUILDS`] for TLS and
/// for an async runtime. `Ok` carries the number of builds checked.
pub fn check_web(root: &Path) -> Result<usize, String> {
    let json = web_metadata(root)?;
    match (
        check_web_tls(&json, WEB_BUILDS),
        check_web_async_runtime(&json, WEB_BUILDS, NO_ASYNC_RUNTIME),
    ) {
        (Ok(builds), Ok(_)) => Ok(builds),
        (tls, runtime) => Err([tls.err(), runtime.err()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// Checks that each browser build in `builds` links no TLS ([`NO_WEB_TLS`]). `json` is a wasm32
/// resolve ([`web_metadata`]), so every edge in it is followed. `Ok` carries the number of
/// builds checked; `Err` lists one line per build and package, with the path.
pub fn check_web_tls(json: &Value, builds: &[(&str, &[&str])]) -> Result<usize, String> {
    check_web_builds(
        json,
        builds,
        NO_WEB_TLS,
        "TLS, which a browser build leaves to the page (BUILD-31)",
    )
}

/// Checks that each browser build in `builds` links no package in `runtimes` (KERNEL-D8) on a
/// wasm32 resolve ([`web_metadata`]): unlike [`check_async_runtime`], edges only WebAssembly
/// asks for are followed. `Ok` carries the number of builds checked.
pub fn check_web_async_runtime(
    json: &Value,
    builds: &[(&str, &[&str])],
    runtimes: &[&str],
) -> Result<usize, String> {
    check_web_builds(json, builds, runtimes, "an async runtime (KERNEL-D8)")
}

fn check_web_builds(
    json: &Value,
    builds: &[(&str, &[&str])],
    forbidden: &[&str],
    what: &str,
) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    for (crate_name, features) in builds {
        let build = if features.is_empty() {
            "no default features".to_string()
        } else {
            format!("no default features but {}", features.join(", "))
        };
        let on = features.iter().map(|f| f.to_string()).collect();
        for (name, path) in web_links(&meta, crate_name, on, forbidden)? {
            errors.push(format!(
                "{crate_name} for wasm32 with {build} links {name}, {what}: {path}"
            ));
        }
    }
    if errors.is_empty() {
        Ok(builds.len())
    } else {
        Err(errors.join("\n"))
    }
}

/// Checks a game for `xtask web`: the game package `game`, built with its default features as
/// `cargo build --bin` builds it, links no TLS on a wasm32 resolve of its workspace. `Err` names
/// each path and says what to change.
pub fn check_web_game(json: &Value, game: &str) -> Result<(), String> {
    let meta = Metadata::parse(json)?;
    let found = web_links(
        &meta,
        game,
        BTreeSet::from(["default".to_string()]),
        NO_WEB_TLS,
    )?;
    if found.is_empty() {
        return Ok(());
    }
    let mut text = String::new();
    for (name, path) in found {
        text.push_str(&format!("{game} links {name} for wasm32: {path}\n"));
    }
    text.push_str(
        "A browser build links no TLS: the page does TLS for fetch and WebTransport. Turn off \
         euc_client's `https` feature, which is a default one: depend on euc_client with \
         default-features = false and list the features the game uses (BUILD-31).",
    );
    Err(text)
}

/// The packages in `forbidden` a build of the workspace crate `crate_name` with `features`
/// links, each with its path from the crate.
fn web_links(
    meta: &Metadata,
    crate_name: &str,
    features: BTreeSet<String>,
    forbidden: &[&str],
) -> Result<Vec<(String, String)>, String> {
    let root = meta
        .members
        .iter()
        .find(|id| meta.packages[*id].name == crate_name)
        .ok_or_else(|| format!("{crate_name} is not a workspace crate"))?;
    let parents = meta.closure(root, features);
    Ok(parents
        .keys()
        .filter(|found| *found != root)
        .filter(|found| forbidden.contains(&meta.packages[*found].name.as_str()))
        .map(|found| {
            (
                meta.packages[found].name.clone(),
                meta.path(&parents, found).join(" -> "),
            )
        })
        .collect())
}

/// Checks that no `shared`, `server` or `client` workspace crate links a package in `runtimes`
/// in its normal closure (only `tool` and `service` crates may), leaving out edges only
/// WebAssembly targets ask for (`target_arch` wasm32/wasm64, `target_family = "wasm"`,
/// `target_os = "emscripten"`, alone or as a direct term of `all`). `shared` crates are
/// built with no features of their own, and `server` and `client` crates with their defaults.
/// A `client` crate may link a runtime [`RUNTIME_EXCEPTIONS`] names when no path to it is left
/// once the exception's package is taken out of the graph; a path that is left is the one
/// reported. `Ok` carries the number of crates checked; `Err` lists one line per crate and
/// runtime, with the path.
pub fn check_async_runtime(json: &Value, runtimes: &[&str]) -> Result<usize, String> {
    async_runtime_on(json, runtimes, Platforms::NotWasm)
}

/// [`check_async_runtime`], following the edges `on` says.
fn async_runtime_on(json: &Value, runtimes: &[&str], on: Platforms) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    let mut checked = 0;
    for id in &meta.members {
        let package = &meta.packages[id];
        let roots = match package.side.as_deref() {
            Some("shared") => BTreeSet::new(),
            Some("server" | "client") => BTreeSet::from(["default".to_string()]),
            _ => continue,
        };
        checked += 1;
        let parents = meta.walk(id, roots.clone(), false, on, &[]).0;
        for found in parents.keys() {
            let target = &meta.packages[found];
            if !runtimes.contains(&target.name.as_str()) {
                continue;
            }
            let through: Vec<&str> = RUNTIME_EXCEPTIONS
                .iter()
                .filter(|e| e.runtime == target.name && package.side.as_deref() == Some("client"))
                .map(|e| e.only_through)
                .collect();
            let mut path = meta.path(&parents, found);
            if !through.is_empty() {
                // The walk again without the packages this runtime may come through.
                let rest = meta.walk(id, roots.clone(), false, on, &through).0;
                if !rest.contains_key(found) {
                    continue;
                }
                path = meta.path(&rest, found);
            }
            errors.push(format!(
                "{} ({}) links {}, an async runtime (KERNEL-D8): {}",
                package.name,
                package.side.as_deref().unwrap_or_default(),
                target.name,
                path.join(" -> ")
            ));
        }
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors.join("\n"))
    }
}

/// Checks a parsed `cargo metadata` document. `Ok` carries the number of crates checked; `Err`
/// lists one line per crate and forbidden package, with the path from the crate to it.
pub fn check_metadata(json: &Value) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    let mut checked = 0;
    for id in &meta.members {
        let package = &meta.packages[id];
        if !matches!(package.side.as_deref(), Some("shared" | "server")) {
            continue;
        }
        checked += 1;
        let roots = if package.side.as_deref() == Some("server") {
            BTreeSet::from(["default".to_string()])
        } else {
            BTreeSet::new()
        };
        let (parents, enabled) = meta.walk(id, roots, false, Platforms::All, &[]);
        for (found, features) in &enabled {
            for (krate, feature) in CLIENT_FEATURES {
                let package_found = &meta.packages[found];
                if package_found.name == *krate && package_found.turns_on(features, feature) {
                    errors.push(format!(
                        "{} ({}) turns on {krate}/{feature}, which is for clients: {}",
                        package.name,
                        package.side.as_deref().unwrap_or_default(),
                        meta.path(&parents, found).join(" -> ")
                    ));
                }
            }
        }
        for found in parents.keys() {
            if found == id {
                continue;
            }
            let target = &meta.packages[found];
            let reason = if FORBIDDEN.contains(&target.name.as_str()) {
                "a forbidden package".to_string()
            } else if meta.members.contains(found)
                && matches!(target.side.as_deref(), Some("client" | "tool" | "service"))
            {
                format!("a {} crate", target.side.as_deref().unwrap_or_default())
            } else {
                continue;
            };
            errors.push(format!(
                "{} ({}) links {}, {reason}: {}",
                package.name,
                package.side.as_deref().unwrap_or_default(),
                target.name,
                meta.path(&parents, found).join(" -> ")
            ));
        }
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors.join("\n"))
    }
}

struct Package {
    name: String,
    side: Option<String>,
    features: BTreeMap<String, Vec<String>>,
    deps: Vec<DepDecl>,
}

/// One normal-dependency or dev-dependency entry of a manifest.
struct DepDecl {
    /// A dev-dependency: built only for the package's own tests, examples and benches.
    dev: bool,
    /// The name features refer to it by: the rename if there is one.
    key: String,
    package: String,
    optional: bool,
    default_features: bool,
    features: Vec<String>,
    /// Only WebAssembly targets ask for it ([`wasm_only_target`]).
    wasm_only: bool,
    /// Only targets other than WebAssembly ask for it ([`native_only_target`]).
    native_only: bool,
}

/// Which dependency edges a walk follows, by the targets they are for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Platforms {
    /// Every edge, so a crate that is clean is clean on every platform.
    All,
    /// Not the edges only WebAssembly targets ask for.
    NotWasm,
    /// A wasm32 build: not the edges only other targets ask for.
    Wasm,
}

/// Package id to the package that first pulled it in (`None` for the root).
type Parents = BTreeMap<String, Option<String>>;

struct Metadata {
    packages: BTreeMap<String, Package>,
    /// Package id to (package name, extern name) to resolved package id.
    resolved: BTreeMap<String, BTreeMap<(String, String), String>>,
    members: Vec<String>,
}

impl Package {
    /// Whether the `requested` features are or turn on the package's own `feature`.
    fn turns_on(&self, requested: &BTreeSet<String>, feature: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<&str> = requested.iter().map(String::as_str).collect();
        while let Some(name) = stack.pop() {
            if name == feature {
                return true;
            }
            if seen.insert(name) {
                stack.extend(
                    self.features
                        .get(name)
                        .into_iter()
                        .flatten()
                        .map(String::as_str),
                );
            }
        }
        false
    }
}

impl Metadata {
    fn parse(json: &Value) -> Result<Self, String> {
        let mut packages = BTreeMap::new();
        for package in array(json, "packages")? {
            let id = string(package, "id")?;
            let side = package
                .pointer("/metadata/euc/side")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mut features = BTreeMap::new();
            if let Some(table) = package.get("features").and_then(Value::as_object) {
                for (name, entries) in table {
                    let entries = entries
                        .as_array()
                        .map(|list| {
                            list.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    features.insert(name.clone(), entries);
                }
            }
            let mut deps = Vec::new();
            for dep in array(package, "dependencies")? {
                // `null` is a normal dependency. "dev" and "build" never reach the binary; dev
                // edges are kept for the lean check's own-dev-dependency walk.
                let dev = match dep.get("kind").and_then(Value::as_str) {
                    None => false,
                    Some("dev") => true,
                    Some(_) => continue,
                };
                let name = string(dep, "name")?;
                let key = dep
                    .get("rename")
                    .and_then(Value::as_str)
                    .map_or_else(|| name.clone(), str::to_string);
                deps.push(DepDecl {
                    dev,
                    key,
                    package: name,
                    optional: dep.get("optional").and_then(Value::as_bool) == Some(true),
                    default_features: dep.get("uses_default_features").and_then(Value::as_bool)
                        != Some(false),
                    features: dep
                        .get("features")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                    wasm_only: dep
                        .get("target")
                        .and_then(Value::as_str)
                        .is_some_and(wasm_only_target),
                    native_only: dep
                        .get("target")
                        .and_then(Value::as_str)
                        .is_some_and(native_only_target),
                });
            }
            packages.insert(
                id,
                Package {
                    name: string(package, "name")?,
                    side,
                    features,
                    deps,
                },
            );
        }
        let mut resolved = BTreeMap::new();
        let nodes = json
            .get("resolve")
            .and_then(|resolve| resolve.get("nodes"))
            .and_then(Value::as_array)
            .ok_or("cargo metadata has no resolve graph")?;
        for node in nodes {
            let id = string(node, "id")?;
            let mut edges = BTreeMap::new();
            for dep in array(node, "deps")? {
                let pkg = string(dep, "pkg")?;
                let normal = array(dep, "dep_kinds")?.iter().any(|kind| {
                    kind.get("kind")
                        .is_none_or(|kind| kind.is_null() || kind == "dev")
                });
                let Some(target) = packages.get(&pkg).filter(|_| normal) else {
                    continue;
                };
                edges.insert((target.name.clone(), string(dep, "name")?), pkg);
            }
            resolved.insert(id, edges);
        }
        let members = array(json, "workspace_members")?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        Ok(Self {
            packages,
            resolved,
            members,
        })
    }

    /// Every package a build of `root` with `features` links, each with the package that first
    /// pulled it in.
    fn closure(&self, root: &str, features: BTreeSet<String>) -> Parents {
        self.walk(root, features, false, Platforms::All, &[]).0
    }

    /// Every package a build of `root`'s own tests links with no features asked for: its
    /// dev-dependencies join, though theirs do not. Also gives the features each package ends
    /// up with.
    fn closure_with_dev(&self, root: &str) -> (Parents, BTreeMap<String, BTreeSet<String>>) {
        self.walk(root, BTreeSet::new(), true, Platforms::All, &[])
    }

    /// `without` names packages left out of the graph: no edge into them is followed.
    fn walk(
        &self,
        root: &str,
        features: BTreeSet<String>,
        root_dev: bool,
        on: Platforms,
        without: &[&str],
    ) -> (Parents, BTreeMap<String, BTreeSet<String>>) {
        let mut parents = BTreeMap::from([(root.to_string(), None)]);
        let mut enabled: BTreeMap<String, BTreeSet<String>> =
            BTreeMap::from([(root.to_string(), features)]);
        let mut queue = VecDeque::from([root.to_string()]);
        while let Some(id) = queue.pop_front() {
            let Some(package) = self.packages.get(&id) else {
                continue;
            };
            let dev = root_dev && id == root;
            for (target, features) in self.active_edges(&id, package, &enabled[&id], dev, on) {
                if without.contains(&self.packages[&target].name.as_str()) {
                    continue;
                }
                let first = !parents.contains_key(&target);
                if first {
                    parents.insert(target.clone(), Some(id.clone()));
                }
                let set = enabled.entry(target.clone()).or_default();
                let before = set.len();
                set.extend(features);
                // A first visit, or new features that may turn on more optional dependencies.
                if (first || set.len() != before) && !queue.contains(&target) {
                    queue.push_back(target);
                }
            }
        }
        (parents, enabled)
    }

    /// The dependencies `package` links with `requested` features on, its dev-dependencies too
    /// when `dev`, and the features it asks each of them for.
    fn active_edges(
        &self,
        id: &str,
        package: &Package,
        requested: &BTreeSet<String>,
        dev: bool,
        on: Platforms,
    ) -> Vec<(String, BTreeSet<String>)> {
        let optional: BTreeSet<&str> = package
            .deps
            .iter()
            .filter(|dep| dep.optional)
            .map(|dep| dep.key.as_str())
            .collect();
        let explicit_dep_syntax = package
            .features
            .values()
            .flatten()
            .any(|entry| entry.starts_with("dep:"));
        let mut seen = BTreeSet::new();
        let mut on_deps = BTreeSet::new();
        let mut dep_features: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut weak = Vec::new();
        let mut stack: Vec<String> = requested.iter().cloned().collect();
        while let Some(feature) = stack.pop() {
            if !seen.insert(feature.clone()) {
                continue;
            }
            let Some(entries) = package.features.get(&feature) else {
                // An optional dependency's implicit feature, when no `dep:` entry hides it.
                if !explicit_dep_syntax && optional.contains(feature.as_str()) {
                    on_deps.insert(feature);
                }
                continue;
            };
            for entry in entries {
                if let Some(dep) = entry.strip_prefix("dep:") {
                    on_deps.insert(dep.to_string());
                } else if let Some((dep, feat)) = entry.split_once("?/") {
                    weak.push((dep.to_string(), feat.to_string()));
                } else if let Some((dep, feat)) = entry.split_once('/') {
                    if optional.contains(dep) {
                        on_deps.insert(dep.to_string());
                    }
                    dep_features
                        .entry(dep.to_string())
                        .or_default()
                        .insert(feat.to_string());
                } else {
                    stack.push(entry.clone());
                }
            }
        }
        for (dep, feat) in weak {
            if on_deps.contains(&dep) || !optional.contains(dep.as_str()) {
                dep_features.entry(dep).or_default().insert(feat);
            }
        }
        let edges = self.resolved.get(id);
        let mut out = Vec::new();
        for dep in &package.deps {
            if (dep.dev && !dev)
                || (dep.optional && !on_deps.contains(&dep.key))
                || (on == Platforms::NotWasm && dep.wasm_only)
                || (on == Platforms::Wasm && dep.native_only)
            {
                continue;
            }
            let extern_name = dep.key.replace('-', "_");
            let Some(target) = edges.and_then(|edges| {
                edges
                    .get(&(dep.package.clone(), extern_name))
                    .or_else(|| edges.get(&(dep.package.clone(), dep.key.clone())))
            }) else {
                // Not in the resolve graph: no build of the workspace turns it on.
                continue;
            };
            let mut features: BTreeSet<String> = dep.features.iter().cloned().collect();
            if dep.default_features {
                features.insert("default".to_string());
            }
            if let Some(extra) = dep_features.get(&dep.key) {
                features.extend(extra.iter().cloned());
            }
            out.push((target.clone(), features));
        }
        out
    }

    /// Package names from the root to `id`.
    fn path(&self, parents: &Parents, id: &str) -> Vec<String> {
        let mut path = vec![self.packages[id].name.clone()];
        let mut at = id.to_string();
        while let Some(Some(parent)) = parents.get(&at) {
            path.push(self.packages[parent].name.clone());
            at = parent.clone();
        }
        path.reverse();
        path
    }
}

/// Whether a dependency's `target` holds only on WebAssembly: a `wasm32-*` triple, or a cfg
/// that is one of [`WASM_TERMS`] or `all(...)` with one of them as its own term. winit reaches
/// `wasm-bindgen-futures` under `target_family = "wasm"`, and that reaches tokio under
/// `target_os = "emscripten"`. Anything else (`any`, `not`, other nesting) counts as every
/// target, so the check errs toward following the edge.
fn wasm_only_target(target: &str) -> bool {
    let compact: String = target.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.starts_with("wasm32-") {
        return true;
    }
    cfg_holds_only_with(&compact, is_wasm_term)
}

/// Whether a dependency's `target` holds only off WebAssembly, so a wasm32 build leaves the
/// edge out: a cfg that is `not(target_arch = "wasm32")` or `not(target_family = "wasm")`, or
/// `all(...)` with one of them as its own term. Anything else counts as every target, so the
/// browser check errs toward following the edge.
fn native_only_target(target: &str) -> bool {
    let compact: String = target.chars().filter(|c| !c.is_whitespace()).collect();
    cfg_holds_only_with(&compact, |term| NOT_WASM32_TERMS.contains(&term))
}

/// Whether `compact` (a target without spaces) is `cfg(term)` or `cfg(all(..., term, ...))` for
/// a term `holds` accepts.
fn cfg_holds_only_with(compact: &str, holds: impl Fn(&str) -> bool) -> bool {
    let Some(expr) = compact
        .strip_prefix("cfg(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    if holds(expr) {
        return true;
    }
    let Some(terms) = expr
        .strip_prefix("all(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut start = 0;
    for (i, c) in terms.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                if holds(&terms[start..i]) {
                    return true;
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    holds(&terms[start..])
}

/// cfg terms, without spaces, that do not hold on `wasm32-unknown-unknown`.
const NOT_WASM32_TERMS: &[&str] = &["not(target_arch=\"wasm32\")", "not(target_family=\"wasm\")"];

/// cfg terms, without spaces, that hold only on WebAssembly targets.
const WASM_TERMS: &[&str] = &[
    "target_arch=\"wasm32\"",
    "target_arch=\"wasm64\"",
    "target_family=\"wasm\"",
    // Emscripten's other target, asmjs, left Rust in 1.73.
    "target_os=\"emscripten\"",
];

fn is_wasm_term(term: &str) -> bool {
    WASM_TERMS.contains(&term)
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("cargo metadata: no `{key}` array"))
}

fn string(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("cargo metadata: no `{key}` string"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A dependency entry: (package, optional, default features, features asked for).
    type Dep<'a> = (&'a str, bool, bool, &'a [&'a str]);

    struct Fixture {
        packages: Vec<Value>,
        nodes: Vec<Value>,
        members: Vec<String>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                packages: Vec::new(),
                nodes: Vec::new(),
                members: Vec::new(),
            }
        }

        fn add(
            &mut self,
            name: &str,
            side: Option<&str>,
            features: Value,
            deps: &[Dep],
            dev: &[&str],
        ) -> &mut Self {
            let mut entries: Vec<Value> = deps
                .iter()
                .map(|(dep, optional, default, feats)| {
                    json!({"name": dep, "kind": null, "rename": null, "optional": optional,
                           "uses_default_features": default, "features": feats, "target": null})
                })
                .collect();
            entries.extend(dev.iter().map(|dep| {
                json!({"name": dep, "kind": "dev", "rename": null, "optional": false,
                       "uses_default_features": true, "features": [], "target": null})
            }));
            let mut metadata = json!(null);
            if let Some(side) = side {
                metadata = json!({"euc": {"side": side, "ships": true}});
                self.members.push(format!("{name}#0.1.0"));
            }
            self.packages.push(json!({
                "id": format!("{name}#0.1.0"), "name": name, "features": features,
                "dependencies": entries, "metadata": metadata,
            }));
            let resolve_deps: Vec<Value> = deps
                .iter()
                .map(|(dep, ..)| (dep, json!(null)))
                .chain(dev.iter().map(|dep| (dep, json!("dev"))))
                .map(|(dep, kind)| {
                    json!({"name": dep, "pkg": format!("{dep}#0.1.0"),
                           "dep_kinds": [{"kind": kind, "target": null}]})
                })
                .collect();
            self.nodes
                .push(json!({"id": format!("{name}#0.1.0"), "deps": resolve_deps}));
            self
        }

        /// A dev-dependency of `name` on `dep` that asks for `features` (and its defaults
        /// unless `default` is false).
        fn dev_dep(
            &mut self,
            name: &str,
            dep: &str,
            default: bool,
            features: &[&str],
        ) -> &mut Self {
            let id = format!("{name}#0.1.0");
            let package = self.packages.iter_mut().find(|p| p["id"] == id).unwrap();
            package["dependencies"].as_array_mut().unwrap().push(json!({
                "name": dep, "kind": "dev", "rename": null, "optional": false,
                "uses_default_features": default, "features": features, "target": null}));
            let node = self.nodes.iter_mut().find(|n| n["id"] == id).unwrap();
            node["deps"].as_array_mut().unwrap().push(json!({
                "name": dep, "pkg": format!("{dep}#0.1.0"),
                "dep_kinds": [{"kind": "dev", "target": null}]}));
            self
        }

        fn json(&self) -> Value {
            json!({"packages": self.packages, "resolve": {"nodes": self.nodes},
                   "workspace_members": self.members})
        }
    }

    /// A platform crate whose window support is an optional winit.
    fn workspace(platform_default: bool, platform_features: &[&str]) -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_transport",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, platform_default, platform_features)],
                &["euc_editor"],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"default": ["window"], "window": ["dep:winit"]}),
                &[("winit", true, true, &[]), ("libloading", false, true, &[])],
                &[],
            )
            .add(
                "winit",
                None,
                json!({"default": []}),
                &[("raw-window-handle", false, true, &[])],
                &[],
            )
            .add("raw-window-handle", None, json!({}), &[], &[])
            .add("libloading", None, json!({}), &[], &[])
            .add(
                "euc_editor",
                Some("tool"),
                json!({}),
                &[("euc_platform", false, true, &["window"])],
                &[],
            );
        fixture.json()
    }

    #[test]
    fn a_shared_crate_that_reaches_winit_reports_the_path() {
        // Transport takes platform's default features, which turn winit on.
        let err = check_metadata(&workspace(true, &[])).unwrap_err();
        assert_eq!(
            err,
            "euc_transport (shared) links winit, a forbidden package: euc_transport -> euc_platform -> winit"
        );
    }

    #[test]
    fn a_shared_crate_with_screen_readers_is_refused() {
        // AccessKit is the screen-reader bridge (UI-12): a client feature of platform's. A shared
        // crate that asks for it would put it into a server.
        let platform = json!({"accessibility": ["window", "dep:accesskit"], "window": []});
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &["accessibility"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                platform.clone(),
                &[("accesskit", true, true, &[])],
                &[],
            )
            .add("accesskit", None, json!({}), &[], &[]);
        assert_eq!(
            check_metadata(&fixture.json()).unwrap_err(),
            "euc_sim (shared) links accesskit, a forbidden package: euc_sim -> euc_platform -> accesskit"
        );
        // Without the feature, platform links no AccessKit.
        let mut clean = Fixture::new();
        clean
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &[])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                platform,
                &[("accesskit", true, true, &[])],
                &[],
            )
            .add("accesskit", None, json!({}), &[], &[]);
        assert!(check_metadata(&clean.json()).is_ok());
    }

    #[test]
    fn a_shared_crate_with_sdl3_is_refused() {
        // SDL3 is the desktop gamepad backend (PLAT-10): a client feature of platform's. A shared
        // crate that asks for it would put SDL into a server.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &["gamepads"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"default": ["gamepads"], "gamepads": ["dep:sdl3-sys"]}),
                &[("sdl3-sys", true, true, &[])],
                &[],
            )
            .add("sdl3-sys", None, json!({"default": []}), &[], &[]);
        assert_eq!(
            check_metadata(&fixture.json()).unwrap_err(),
            "euc_sim (shared) links sdl3-sys, a forbidden package: euc_sim -> euc_platform -> sdl3-sys"
        );
        // Without the feature, platform links no SDL.
        let mut clean = Fixture::new();
        clean
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &[])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"default": ["gamepads"], "gamepads": ["dep:sdl3-sys"]}),
                &[("sdl3-sys", true, true, &[])],
                &[],
            )
            .add("sdl3-sys", None, json!({"default": []}), &[], &[]);
        assert!(check_metadata(&clean.json()).is_ok());
    }

    #[test]
    fn a_shared_crate_with_the_clipboard_is_refused() {
        // arboard is the desktop clipboard (PLAT-07), under platform's `window` feature: a
        // shared crate that asks for it would put a display connection into a server.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &["window"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"default": ["window"], "window": ["dep:arboard"]}),
                &[("arboard", true, true, &[])],
                &[],
            )
            .add("arboard", None, json!({"default": []}), &[], &[]);
        assert_eq!(
            check_metadata(&fixture.json()).unwrap_err(),
            "euc_sim (shared) links arboard, a forbidden package: euc_sim -> euc_platform -> arboard"
        );
    }

    #[test]
    fn a_shared_crate_with_the_system_language_is_refused() {
        // sys-locale is the player's system language (UI-36), under platform's `window` feature:
        // a server has no player to ask.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &["window"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"default": ["window"], "window": ["dep:sys-locale"]}),
                &[("sys-locale", true, true, &[])],
                &[],
            )
            .add("sys-locale", None, json!({"default": []}), &[], &[]);
        assert_eq!(
            check_metadata(&fixture.json()).unwrap_err(),
            "euc_sim (shared) links sys-locale, a forbidden package: euc_sim -> euc_platform -> sys-locale"
        );
    }

    #[test]
    fn an_edge_that_asks_for_the_feature_turns_the_dependency_on() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &["window"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"window": ["dep:winit"]}),
                &[("winit", true, true, &[])],
                &[],
            )
            .add("winit", None, json!({}), &[], &[]);
        let err = check_metadata(&fixture.json()).unwrap_err();
        assert!(err.contains("euc_sim -> euc_platform -> winit"), "{err}");
    }

    /// A voxel crate whose `unfinished` feature only its own tests turn on, a game crate that
    /// links it asking for `game_asks`, and the voxel crate's defaults.
    fn unfinished_workspace(game_asks: &[&str], voxel_default: &[&str]) -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "game",
                Some("shared"),
                json!({}),
                &[("voxel_net", false, true, game_asks)],
                &[],
            )
            .add(
                "voxel_net",
                Some("shared"),
                json!({"default": voxel_default, "via": ["unfinished"], "unfinished": []}),
                &[],
                &[],
            );
        fixture.dev_dep("voxel_net", "voxel_net", true, &["unfinished"]);
        fixture.json()
    }

    #[test]
    fn an_unfinished_feature_only_the_crates_own_tests_turn_on_passes() {
        let rules = &[("voxel_net", "unfinished")];
        assert_eq!(
            check_unfinished(&unfinished_workspace(&[], &[]), rules),
            Ok(1)
        );
    }

    #[test]
    fn an_unfinished_feature_a_build_turns_on_is_refused() {
        let rules = &[("voxel_net", "unfinished")];
        let err = check_unfinished(&unfinished_workspace(&["via"], &[]), rules).unwrap_err();
        assert!(
            err.contains("game turns on voxel_net's unfinished"),
            "{err}"
        );
        assert!(err.contains("game -> voxel_net"), "{err}");
        let err = check_unfinished(&unfinished_workspace(&[], &["unfinished"]), rules).unwrap_err();
        assert!(err.contains("voxel_net -> (its default features)"), "{err}");
        assert!(
            check_unfinished(&unfinished_workspace(&[], &[]), &[("voxel_net", "gone")]).is_err()
        );
    }

    /// C2: a crate's non-default feature that asks for the unfinished one is refused too, as
    /// is a dependency entry that names it, default or not, and through `?/` on an optional
    /// dependency; the owner's dev-dependency on itself stays the one allowed edge.
    #[test]
    fn an_unfinished_feature_a_non_default_feature_names_is_refused() {
        let rules = &[("voxel_net", "unfinished")];
        let mut fixture = Fixture::new();
        fixture
            .add(
                "game",
                Some("shared"),
                json!({"vox": ["voxel_net/via"], "maybe": ["voxel_net?/unfinished"]}),
                &[("voxel_net", false, true, &[])],
                &[],
            )
            .add(
                "voxel_net",
                Some("shared"),
                json!({"via": ["unfinished"], "unfinished": []}),
                &[],
                &[],
            );
        fixture.dev_dep("voxel_net", "voxel_net", true, &["unfinished"]);
        let err = check_unfinished(&fixture.json(), rules).unwrap_err();
        assert!(
            err.contains("game feature \"vox\" names voxel_net's unfinished"),
            "{err}"
        );
        assert!(err.contains("\"voxel_net?/unfinished\""), "{err}");
        assert!(!err.contains("voxel_net names"), "{err}");
        // A dev-dependency of another crate that asks for it is refused as well.
        let mut fixture = Fixture::new();
        fixture.add("tool", Some("tool"), json!({}), &[], &[]).add(
            "voxel_net",
            Some("shared"),
            json!({"unfinished": []}),
            &[],
            &[],
        );
        fixture.dev_dep("tool", "voxel_net", true, &["unfinished"]);
        let err = check_unfinished(&fixture.json(), rules).unwrap_err();
        assert!(err.contains("tool names voxel_net's unfinished"), "{err}");
        assert!(err.contains("dev-dependency"), "{err}");
    }

    #[test]
    fn a_clean_workspace_passes() {
        // Default features are off on the shared edge, so platform's client-only `window`
        // default is not counted; the tool crate turns `window` on only for itself, and the
        // dev-dependency on it does not count.
        assert_eq!(check_metadata(&workspace(false, &[])), Ok(2));
    }

    #[test]
    fn a_shared_crate_that_links_a_client_crate_fails() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_mid", false, true, &[])],
                &[],
            )
            .add(
                "euc_mid",
                None,
                json!({"default": ["draw"], "draw": ["euc_render/fast"]}),
                &[("euc_render", true, false, &[])],
                &[],
            )
            .add("euc_render", Some("client"), json!({"fast": []}), &[], &[]);
        let err = check_metadata(&fixture.json()).unwrap_err();
        assert_eq!(
            err,
            "euc_sim (shared) links euc_render, a client crate: euc_sim -> euc_mid -> euc_render"
        );
    }

    #[test]
    fn a_shared_crate_that_links_a_service_crate_fails() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_online_svc", false, true, &[])],
                &[],
            )
            .add("euc_online_svc", Some("service"), json!({}), &[], &[]);
        let err = check_metadata(&fixture.json()).unwrap_err();
        assert_eq!(
            err,
            "euc_sim (shared) links euc_online_svc, a service crate: euc_sim -> euc_online_svc"
        );
    }

    /// TRAN-35 (reviews/tran35-crate-ruling.md C6): the dedicated server's crate may never
    /// link the WebTransport gateway, which brings tokio and quinn.
    #[test]
    fn the_dedicated_server_linking_the_gateway_fails() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_server",
                Some("server"),
                json!({}),
                &[("euc_webtransport_gw", false, true, &[])],
                &[],
            )
            .add("euc_webtransport_gw", Some("service"), json!({}), &[], &[]);
        let err = check_metadata(&fixture.json()).unwrap_err();
        assert_eq!(
            err,
            "euc_server (server) links euc_webtransport_gw, a service crate: euc_server -> \
             euc_webtransport_gw"
        );
    }

    #[test]
    fn closure_sides_lists_the_workspace_crates_a_build_links() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_mid", false, true, &[])],
                &[],
            )
            .add(
                "euc_mid",
                None,
                json!({"default": ["draw"], "draw": ["euc_render/fast"]}),
                &[("euc_render", true, false, &[])],
                &[],
            )
            .add("euc_render", Some("client"), json!({"fast": []}), &[], &[]);
        let sides = closure_sides(&fixture.json(), "euc_sim", &[], false).unwrap();
        assert_eq!(
            sides,
            [
                ("euc_render".to_string(), "client".to_string()),
                ("euc_sim".to_string(), "shared".to_string())
            ]
        );
        let server = euc_build::BuildProfile {
            packages: vec!["euc_sim".into()],
            ..euc_build::BuildProfile::get(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
                "server-ship",
            )
            .unwrap()
        };
        let err = server.check_closure(&sides).unwrap_err();
        assert!(err.contains("euc_render (client)"), "{err}");
        assert!(closure_sides(&fixture.json(), "euc_nope", &[], false).is_err());
    }

    #[test]
    fn weak_and_implicit_features_follow_cargo() {
        // A server crate is a server build, so its default features count.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_dedicated",
                Some("server"),
                json!({"default": ["serde"], "serde": ["winit?/serde"]}),
                &[("winit", true, true, &[])],
                &[],
            )
            .add("winit", None, json!({"serde": []}), &[], &[]);
        // `winit?/serde` does not turn winit on.
        assert_eq!(check_metadata(&fixture.json()), Ok(1));
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_dedicated",
                Some("server"),
                json!({"default": ["winit"]}),
                &[("winit", true, true, &[])],
                &[],
            )
            .add("winit", None, json!({}), &[], &[]);
        // An optional dependency's implicit feature does.
        assert_eq!(
            check_metadata(&fixture.json()),
            Err(
                "euc_dedicated (server) links winit, a forbidden package: euc_dedicated -> winit"
                    .into()
            )
        );
    }

    /// A shared SDK, a client and a tool, each able to reach tokio.
    fn runtime_workspace(sdk_to_tokio: bool, client_feature: bool) -> Fixture {
        let mut fixture = Fixture::new();
        let sdk_deps: &[Dep] = if sdk_to_tokio {
            &[("tokio", false, true, &[])]
        } else {
            &[]
        };
        fixture
            .add("euc_online", Some("shared"), json!({}), sdk_deps, &[])
            .add(
                "euc_game",
                Some("client"),
                json!({"default": [], "services": ["dep:tokio"]}),
                &[("euc_online", false, true, &[]), ("tokio", true, true, &[])],
                &[],
            )
            .add(
                "euc_tool",
                Some("tool"),
                json!({}),
                &[("tokio", false, true, &[])],
                &[],
            )
            .add("tokio", None, json!({}), &[], &[]);
        if client_feature {
            let game = fixture
                .packages
                .iter_mut()
                .find(|p| p["name"] == "euc_game")
                .unwrap();
            game["features"]["default"] = json!(["services"]);
        }
        fixture
    }

    #[test]
    fn a_fixture_crate_that_adds_tokio_is_refused() {
        // A tool may link tokio; nothing else here does.
        assert_eq!(
            check_async_runtime(&runtime_workspace(false, false).json(), NO_ASYNC_RUNTIME),
            Ok(2)
        );
        // The shared SDK adding tokio is reported for it and for the client above it.
        let err = check_async_runtime(&runtime_workspace(true, false).json(), NO_ASYNC_RUNTIME)
            .unwrap_err();
        assert_eq!(
            err,
            "euc_online (shared) links tokio, an async runtime (KERNEL-D8): euc_online -> tokio\n\
             euc_game (client) links tokio, an async runtime (KERNEL-D8): euc_game -> euc_online -> tokio"
        );
        // A client's default feature that turns tokio on counts.
        let err = check_async_runtime(&runtime_workspace(false, true).json(), NO_ASYNC_RUNTIME)
            .unwrap_err();
        assert_eq!(
            err,
            "euc_game (client) links tokio, an async runtime (KERNEL-D8): euc_game -> tokio"
        );
    }

    /// The shape of UI-28: a crate of `side` that turns on platform's `accessibility`, whose
    /// winit adapter brings AccessKit's Linux adapter and, under zbus, async-executor and
    /// async-io. `backend` is a runtime of the adapter's own.
    fn screen_reader_workspace(side: &str, backend: Option<&str>) -> Fixture {
        let mut fixture = Fixture::new();
        let mut unix: Vec<Dep> = vec![
            ("async-executor", false, true, &[]),
            ("zbus", false, true, &[]),
        ];
        unix.extend(backend.map(|name| -> Dep { (name, false, true, &[]) }));
        fixture
            .add(
                "euc_game",
                Some(side),
                json!({}),
                &[("euc_platform", false, false, &["accessibility"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"accessibility": ["dep:accesskit_winit"]}),
                &[("accesskit_winit", true, false, &[])],
                &[],
            )
            .add(
                "accesskit_winit",
                None,
                json!({}),
                &[("accesskit_unix", false, true, &[])],
                &[],
            )
            .add("accesskit_unix", None, json!({}), &unix, &[])
            .add(
                "zbus",
                None,
                json!({}),
                &[
                    ("async-executor", false, true, &[]),
                    ("async-io", false, true, &[]),
                ],
                &[],
            )
            .add("async-executor", None, json!({}), &[], &[])
            .add("async-io", None, json!({}), &[], &[]);
        if let Some(name) = backend {
            fixture.add(name, None, json!({}), &[], &[]);
        }
        fixture
    }

    /// `fixture` with a normal dependency of `name` on `dep`, a package it already holds.
    fn with_dep(mut fixture: Fixture, name: &str, dep: &str) -> Value {
        fixture.dev_dep(name, dep, true, &[]);
        let id = format!("{name}#0.1.0");
        let package = fixture.packages.iter_mut().find(|p| p["id"] == id).unwrap();
        let entry = package["dependencies"].as_array_mut().unwrap().last_mut();
        entry.unwrap()["kind"] = json!(null);
        let node = fixture.nodes.iter_mut().find(|n| n["id"] == id).unwrap();
        let edge = node["deps"].as_array_mut().unwrap().last_mut();
        edge.unwrap()["dep_kinds"][0]["kind"] = json!(null);
        fixture.json()
    }

    #[test]
    fn the_accesskit_unix_exception_passes_a_client() {
        // The runtime exceptions name runtimes the check knows, through one package, and tokio
        // and zbus 6's own runtime are not among them (reviews/ui28-ruling.md).
        let names: Vec<_> = RUNTIME_EXCEPTIONS
            .iter()
            .map(|e| (e.runtime, e.only_through))
            .collect();
        assert_eq!(
            names,
            [
                ("async-executor", "accesskit_unix"),
                ("async-io", "accesskit_unix")
            ]
        );
        assert!(names.iter().all(|(r, _)| NO_ASYNC_RUNTIME.contains(r)));
        // The client passes; so does platform, which links none of it without the feature.
        let json = screen_reader_workspace("client", None).json();
        assert_eq!(check_async_runtime(&json, NO_ASYNC_RUNTIME), Ok(2));
    }

    #[test]
    fn a_second_path_to_async_executor_is_refused() {
        // Another crate that pulls zbus: the first path found may be the allowed one, but the
        // error names the one that is not.
        let json = with_dep(screen_reader_workspace("client", None), "euc_game", "zbus");
        assert_eq!(
            check_async_runtime(&json, NO_ASYNC_RUNTIME).unwrap_err(),
            "euc_game (client) links async-executor, an async runtime (KERNEL-D8): euc_game -> zbus -> async-executor\n\
             euc_game (client) links async-io, an async runtime (KERNEL-D8): euc_game -> zbus -> async-io"
        );
        // A path that is only longer than the allowed one counts too.
        let mut fixture = screen_reader_workspace("client", None);
        fixture
            .add(
                "helper",
                None,
                json!({}),
                &[("helper-io", false, true, &[])],
                &[],
            )
            .add(
                "helper-io",
                None,
                json!({}),
                &[("helper-bus", false, true, &[])],
                &[],
            )
            .add(
                "helper-bus",
                None,
                json!({}),
                &[("async-executor", false, true, &[])],
                &[],
            );
        let err = check_async_runtime(&with_dep(fixture, "euc_game", "helper"), NO_ASYNC_RUNTIME)
            .unwrap_err();
        assert_eq!(
            err,
            "euc_game (client) links async-executor, an async runtime (KERNEL-D8): \
             euc_game -> helper -> helper-io -> helper-bus -> async-executor"
        );
    }

    #[test]
    fn tokio_through_accesskit_unix_is_refused() {
        // The adapter's tokio backend, and zbus 6's own runtime, which nobody has allowed.
        for runtime in ["tokio", "zruntime"] {
            let json = screen_reader_workspace("client", Some(runtime)).json();
            assert_eq!(
                check_async_runtime(&json, NO_ASYNC_RUNTIME).unwrap_err(),
                format!(
                    "euc_game (client) links {runtime}, an async runtime (KERNEL-D8): euc_game -> \
                     euc_platform -> accesskit_winit -> accesskit_unix -> {runtime}"
                )
            );
        }
    }

    #[test]
    fn a_shared_or_server_crate_gets_no_exception() {
        for side in ["shared", "server"] {
            let json = screen_reader_workspace(side, None).json();
            assert_eq!(
                check_async_runtime(&json, NO_ASYNC_RUNTIME).unwrap_err(),
                format!(
                    "euc_game ({side}) links async-executor, an async runtime (KERNEL-D8): euc_game -> \
                     euc_platform -> accesskit_winit -> accesskit_unix -> async-executor\n\
                     euc_game ({side}) links async-io, an async runtime (KERNEL-D8): euc_game -> \
                     euc_platform -> accesskit_winit -> accesskit_unix -> zbus -> async-io"
                )
            );
        }
    }

    /// PLAT-46: a store is a client's. A server that turns it on, itself or through a crate it
    /// uses, is refused; a client is not, nor is a test's own dependency.
    #[test]
    fn a_server_crate_that_turns_on_steam_is_refused() {
        let check = |sim: &[&str], server: &[&str]| {
            let mut fixture = Fixture::new();
            let platform = json!({
                "default": [], "steam": [], "steam-server": [], "both": ["steam", "steam-server"]
            });
            fixture
                .add("euc_platform", Some("shared"), platform, &[], &[])
                .add(
                    "euc_sim",
                    Some("shared"),
                    json!({}),
                    &[("euc_platform", false, false, sim)],
                    &[],
                )
                .add(
                    "game_server",
                    Some("server"),
                    json!({}),
                    &[
                        ("euc_sim", false, true, &[]),
                        ("euc_platform", false, false, server),
                    ],
                    &[],
                )
                .add(
                    "game",
                    Some("client"),
                    json!({}),
                    &[("euc_platform", false, false, &["steam"])],
                    &[],
                )
                .dev_dep("euc_platform", "euc_platform", false, &["steam"]);
            check_metadata(&fixture.json())
        };
        assert_eq!(check(&[], &[]), Ok(3));
        // A server's own half of Steam is for servers (PLAT-54), and brings no other.
        assert_eq!(check(&[], &["steam-server"]), Ok(3));
        assert!(check(&[], &["both"]).is_err());
        let manifest =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/core/euc_platform/Cargo.toml");
        let manifest = std::fs::read_to_string(manifest).unwrap();
        assert!(manifest.contains("\nsteam-server = []\n"));
        assert_eq!(
            check(&[], &["steam"]).unwrap_err(),
            "game_server (server) turns on euc_platform/steam, which is for clients: \
             game_server -> euc_platform"
        );
        let err = check(&["steam"], &[]).unwrap_err();
        assert!(err.contains("euc_sim (shared) turns on"), "{err}");
        assert!(err.contains("game_server (server) turns on"), "{err}");
    }

    /// ONLN-18 C2: `euc_tls`'s optional `tokio` feature may be turned on by a service crate
    /// only. A server or client crate that asks for `euc_tls/tokio` links tokio and is refused.
    fn tls_workspace(server_features: &[&str]) -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_tls",
                Some("shared"),
                json!({"default": [], "tokio": ["dep:tokio", "dep:tokio-rustls"]}),
                &[
                    ("tokio", true, true, &[]),
                    ("tokio-rustls", true, false, &[]),
                ],
                &[],
            )
            .add(
                "euc_online_svc",
                Some("service"),
                json!({}),
                &[("euc_tls", false, false, &["tokio"])],
                &[],
            )
            .add(
                "euc_gameplay",
                Some("server"),
                json!({}),
                &[("euc_tls", false, true, server_features)],
                &[],
            )
            .add(
                "tokio-rustls",
                None,
                json!({}),
                &[("tokio", false, true, &[])],
                &[],
            )
            .add("tokio", None, json!({}), &[], &[]);
        fixture.json()
    }

    #[test]
    fn a_server_crate_that_asks_for_euc_tls_tokio_is_refused() {
        // The service turning the feature on is allowed, and does not leak into the server.
        assert_eq!(
            check_async_runtime(&tls_workspace(&[]), NO_ASYNC_RUNTIME),
            Ok(2)
        );
        let err = check_async_runtime(&tls_workspace(&["tokio"]), NO_ASYNC_RUNTIME).unwrap_err();
        assert!(
            err.starts_with(
                "euc_gameplay (server) links tokio, an async runtime (KERNEL-D8): euc_gameplay -> euc_tls -> tokio"
            ),
            "{err}"
        );
        assert!(!err.contains("euc_online_svc"), "{err}");
    }

    /// The workspace packages that can turn on `euc_tls`'s `tokio` feature: by a normal
    /// dependency edge that asks for it, or by a crate feature that names `euc_tls/tokio` or
    /// `euc_tls?/tokio` (#438 review, F2). A package is listed once.
    fn euc_tls_tokio_askers(json: &Value) -> Vec<String> {
        let mut askers = BTreeSet::new();
        for package in json["packages"].as_array().unwrap() {
            let name = package["name"].as_str().unwrap();
            for dep in package["dependencies"].as_array().unwrap() {
                let tokio = dep["features"]
                    .as_array()
                    .is_some_and(|f| f.iter().any(|f| f == "tokio"));
                if dep["name"] == "euc_tls" && tokio && dep["kind"].is_null() {
                    askers.insert(name.to_string());
                }
            }
            let features = package["features"].as_object().into_iter().flatten();
            for (_, enables) in features {
                let asks = enables.as_array().is_some_and(|list| {
                    list.iter()
                        .any(|f| f == "euc_tls/tokio" || f == "euc_tls?/tokio")
                });
                if asks {
                    askers.insert(name.to_string());
                }
            }
        }
        askers.into_iter().collect()
    }

    /// ONLN-18 C2, on the real workspace: only `euc_online_svc` turns on `euc_tls`'s `tokio`,
    /// by an edge or by a feature of its own.
    #[test]
    fn only_the_services_turn_on_euc_tls_tokio() {
        let json = metadata(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(euc_tls_tokio_askers(&json), ["euc_online_svc"]);
    }

    /// F2: a server crate's own feature that names `euc_tls/tokio` (or the weak form) is
    /// found, though no default and no edge turns it on.
    #[test]
    fn a_crate_feature_naming_euc_tls_tokio_is_found() {
        for asks in ["euc_tls/tokio", "euc_tls?/tokio"] {
            let mut json = tls_workspace(&[]);
            let server = json["packages"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|p| p["name"] == "euc_gameplay")
                .unwrap();
            server["features"] = json!({"default": [], "online": [asks]});
            assert_eq!(
                euc_tls_tokio_askers(&json),
                ["euc_gameplay", "euc_online_svc"],
                "{asks}"
            );
        }
        assert_eq!(
            euc_tls_tokio_askers(&tls_workspace(&[])),
            ["euc_online_svc"]
        );
    }

    #[test]
    fn a_wasm32_only_edge_is_not_counted() {
        let mut fixture = runtime_workspace(true, false);
        let sdk = fixture
            .packages
            .iter_mut()
            .find(|p| p["name"] == "euc_online")
            .unwrap();
        sdk["dependencies"][0]["target"] =
            json!("cfg(all(target_arch = \"wasm32\", not(target_os = \"emscripten\")))");
        assert_eq!(
            check_async_runtime(&fixture.json(), NO_ASYNC_RUNTIME),
            Ok(2)
        );
        // The other checks still follow it: it is skipped only here.
        assert!(wasm_only_target("cfg(target_arch = \"wasm32\")"));
        assert!(wasm_only_target("wasm32-unknown-unknown"));
        assert!(!wasm_only_target("cfg(not(target_arch = \"wasm32\"))"));
        assert!(!wasm_only_target(
            "cfg(any(target_arch = \"wasm32\", target_os = \"linux\"))"
        ));
        assert!(!wasm_only_target("cfg(unix)"));
        assert!(wasm_only_target("cfg(target_family = \"wasm\")"));
        assert!(wasm_only_target(
            "cfg(all(target_os = \"emscripten\", wasm_bindgen_unstable_tokio))"
        ));
    }

    /// A client as a wasm32 resolve has it: `https` turns on telemetry's TLS client (rustls and
    /// the platform verifier with its root store), `online` reaches `euc_tls` for the packet
    /// AEAD only (ring). Two games take the client, one with its defaults (`https` on).
    fn web_tls_workspace() -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({"default": ["https", "online"], "https": ["euc_telemetry/https"],
                       "online": ["dep:euc_online"]}),
                &[
                    ("euc_telemetry", false, false, &[]),
                    ("euc_online", true, true, &[]),
                ],
                &[],
            )
            .add(
                "euc_telemetry",
                Some("shared"),
                json!({"default": ["https"], "https": ["dep:euc_tls"]}),
                &[("euc_tls", true, false, &["client"])],
                &[],
            )
            .add(
                "euc_online",
                Some("shared"),
                json!({}),
                &[("euc_tls", false, false, &["aead"])],
                &[],
            )
            .add(
                "euc_tls",
                Some("shared"),
                json!({"client": ["dep:rustls", "dep:rustls-platform-verifier"],
                       "aead": ["dep:ring"]}),
                &[
                    ("rustls", true, false, &[]),
                    ("rustls-platform-verifier", true, true, &[]),
                    ("ring", true, true, &[]),
                ],
                &[],
            )
            .add("rustls", None, json!({}), &[], &[])
            .add(
                "rustls-platform-verifier",
                None,
                json!({}),
                &[
                    ("rustls", false, true, &[]),
                    ("webpki-root-certs", false, true, &[]),
                ],
                &[],
            )
            .add("webpki-root-certs", None, json!({}), &[], &[])
            .add("ring", None, json!({}), &[], &[])
            .add(
                "walker",
                Some("client"),
                json!({}),
                &[("euc_client", false, true, &[])],
                &[],
            )
            .add(
                "walker_2d",
                Some("client"),
                json!({}),
                &[("euc_client", false, false, &[])],
                &[],
            );
        fixture.json()
    }

    #[test]
    fn a_browser_build_with_https_links_tls() {
        let json = web_tls_workspace();
        let https: &[(&str, &[&str])] = &[("euc_client", &["https"])];
        assert_eq!(
            check_web_tls(&json, https).unwrap_err(),
            "euc_client for wasm32 with no default features but https links rustls, TLS, which a \
             browser build leaves to the page (BUILD-31): euc_client -> euc_telemetry -> euc_tls -> rustls\n\
             euc_client for wasm32 with no default features but https links \
             rustls-platform-verifier, TLS, which a browser build leaves to the page (BUILD-31): \
             euc_client -> euc_telemetry -> euc_tls -> rustls-platform-verifier\n\
             euc_client for wasm32 with no default features but https links webpki-root-certs, \
             TLS, which a browser build leaves to the page (BUILD-31): euc_client -> \
             euc_telemetry -> euc_tls -> rustls-platform-verifier -> webpki-root-certs"
        );
        // Without `https` it links none; `online` reaches ring through the AEAD, which is allowed.
        let lean: &[(&str, &[&str])] = &[("euc_client", &[]), ("euc_client", &["online"])];
        assert_eq!(check_web_tls(&json, lean), Ok(2));
        assert!(check_web_tls(&json, &[("euc_nowhere", &[])]).is_err());
    }

    #[test]
    fn a_game_that_turns_https_on_is_refused_for_the_browser() {
        let json = web_tls_workspace();
        let err = check_web_game(&json, "walker").unwrap_err();
        assert!(
            err.starts_with(
                "walker links rustls for wasm32: walker -> euc_client -> euc_telemetry -> euc_tls -> rustls\n"
            ),
            "{err}"
        );
        assert!(
            err.contains("walker links webpki-root-certs for wasm32"),
            "{err}"
        );
        assert!(
            err.contains("the page does TLS for fetch and WebTransport"),
            "{err}"
        );
        assert!(
            err.contains("`https`") && err.contains("default-features = false"),
            "{err}"
        );
        assert_eq!(check_web_game(&json, "walker_2d"), Ok(()));
    }

    #[test]
    fn a_browser_build_that_links_tokio_on_wasm32_is_refused() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({}),
                &[("web-glue", false, true, &[])],
                &[],
            )
            .add(
                "web-glue",
                None,
                json!({}),
                &[("tokio", false, true, &[])],
                &[],
            )
            .add("tokio", None, json!({}), &[], &[]);
        let client = fixture
            .packages
            .iter_mut()
            .find(|p| p["name"] == "euc_client")
            .unwrap();
        client["dependencies"][0]["target"] = json!("cfg(target_arch = \"wasm32\")");
        let json = fixture.json();
        // The native check leaves the wasm-only edge out; on the wasm32 resolve it is followed.
        assert_eq!(check_async_runtime(&json, NO_ASYNC_RUNTIME), Ok(1));
        assert_eq!(
            check_web_async_runtime(&json, &[("euc_client", &[])], NO_ASYNC_RUNTIME).unwrap_err(),
            "euc_client for wasm32 with no default features links tokio, an async runtime \
             (KERNEL-D8): euc_client -> web-glue -> tokio"
        );
    }

    /// A client, and a server crate under it, that reach tokio through `net-glue`, whose edge to
    /// tokio is for `target` only.
    fn runtime_under(target: &str) -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({}),
                &[("euc_wire", false, true, &[])],
                &[],
            )
            .add(
                "euc_wire",
                Some("server"),
                json!({}),
                &[("net-glue", false, true, &[])],
                &[],
            )
            .add(
                "net-glue",
                None,
                json!({}),
                &[("tokio", false, true, &[])],
                &[],
            )
            .add("tokio", None, json!({}), &[], &[]);
        let glue = fixture
            .packages
            .iter_mut()
            .find(|p| p["name"] == "net-glue");
        glue.unwrap()["dependencies"][0]["target"] = json!(target);
        fixture.json()
    }

    /// `json` resolved for `triple` as the check resolves it, with this toolchain's cfgs.
    fn resolved_for(json: Value, triple: &str) -> Value {
        target_resolve(json, Path::new(env!("CARGO_MANIFEST_DIR")), triple).unwrap()
    }

    const WINDOWS: &str = "x86_64-pc-windows-msvc";
    const LINUX: &str = "x86_64-unknown-linux-gnu";

    #[test]
    fn a_runtime_one_shipping_triple_links_is_refused_for_that_triple() {
        let json = runtime_under("cfg(windows)");
        assert_eq!(
            check_triple(&resolved_for(json.clone(), WINDOWS), WINDOWS, &[]).unwrap_err(),
            "for x86_64-pc-windows-msvc: euc_client (client) links tokio, an async runtime \
             (KERNEL-D8): euc_client -> euc_wire -> net-glue -> tokio\n\
             for x86_64-pc-windows-msvc: euc_wire (server) links tokio, an async runtime \
             (KERNEL-D8): euc_wire -> net-glue -> tokio"
        );
        assert_eq!(
            check_triple(&resolved_for(json.clone(), LINUX), LINUX, &[]),
            Ok(2)
        );
        // The pass over every native target still refuses it.
        assert!(check_async_runtime(&json, NO_ASYNC_RUNTIME).is_err());
        // A server build is checked on the triple too.
        let builds: &[(&str, &[&str])] = &[("euc_wire", &[])];
        let err = check_triple(&resolved_for(json, WINDOWS), WINDOWS, builds).unwrap_err();
        assert!(
            err.contains("for x86_64-pc-windows-msvc: euc_wire as a server builds it"),
            "{err}"
        );
    }

    #[test]
    fn the_browser_triple_has_no_webassembly_exemption() {
        let json = runtime_under("cfg(target_family = \"wasm\")");
        // The pass over every native target leaves the edge out, and so does each native resolve.
        assert_eq!(check_async_runtime(&json, NO_ASYNC_RUNTIME), Ok(2));
        assert_eq!(
            check_triple(&resolved_for(json.clone(), LINUX), LINUX, &[]),
            Ok(2)
        );
        let err = check_triple(&resolved_for(json, WEB_TARGET), WEB_TARGET, &[]).unwrap_err();
        assert!(
            err.contains(
                "for wasm32-unknown-unknown: euc_client (client) links tokio, an async runtime \
                 (KERNEL-D8): euc_client -> euc_wire -> net-glue -> tokio"
            ),
            "{err}"
        );
    }

    #[test]
    fn presentation_code_one_shipping_triple_links_is_refused_for_that_triple() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("cpal", false, true, &[])],
                &[],
            )
            .add("cpal", None, json!({}), &[], &[]);
        fixture.packages[0]["dependencies"][0]["target"] = json!(WINDOWS);
        let json = fixture.json();
        assert_eq!(
            check_triple(&resolved_for(json.clone(), WINDOWS), WINDOWS, &[]).unwrap_err(),
            "for x86_64-pc-windows-msvc: euc_sim (shared) links cpal, a forbidden package: \
             euc_sim -> cpal"
        );
        assert_eq!(check_triple(&resolved_for(json, LINUX), LINUX, &[]), Ok(1));
    }

    /// The real workspace on every triple that ships: four native ones and the browser's.
    #[test]
    fn every_shipping_triple_passes_the_server_and_runtime_checks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(check_release(&root), Ok(5));
        // Not vacuous: a client on Windows links wgpu, so a runtime called wgpu is found there.
        let json = target_metadata(&root, WINDOWS).unwrap();
        let err = async_runtime_on(&json, &["wgpu"], Platforms::All).unwrap_err();
        assert!(err.contains("euc_client (client) links wgpu"), "{err}");
    }

    /// Some of what `rustc --print cfg --target wasm32-unknown-unknown` prints.
    const WASM32_CFGS: &str = "panic=\"abort\"\ntarget_arch=\"wasm32\"\ntarget_env=\"\"\n\
        target_family=\"wasm\"\ntarget_feature=\"bulk-memory\"\ntarget_os=\"unknown\"\n\
        target_pointer_width=\"32\"\ntarget_vendor=\"unknown\"\n";

    #[test]
    fn dependency_targets_hold_on_wasm32_as_cargo_decides() {
        let cfgs = parse_cfgs(WASM32_CFGS);
        let holds = |target: &str| target_holds(target, WEB_TARGET, &cfgs);
        assert!(holds("wasm32-unknown-unknown"));
        assert!(!holds("x86_64-pc-windows-msvc"));
        assert!(holds("cfg(target_arch = \"wasm32\")"));
        assert!(holds("cfg(target_family = \"wasm\")"));
        assert!(holds(
            "cfg(all(target_arch = \"wasm32\", not(target_os = \"emscripten\")))"
        ));
        assert!(holds("cfg(any(unix, target_feature = \"bulk-memory\"))"));
        assert!(holds("cfg(not(target_os = \"emscripten\"))"));
        assert!(!holds("cfg(not(target_family = \"wasm\"))"));
        assert!(!holds("cfg(not(target_arch = \"wasm32\"))"));
        assert!(!holds("cfg(unix)"));
        assert!(!holds("cfg(windows)"));
        assert!(!holds("cfg(target_os = \"emscripten\")"));
        assert!(!holds(
            "cfg(all(target_os = \"emscripten\", wasm_bindgen_unstable_tokio))"
        ));
        // What does not parse is followed.
        assert!(holds("cfg(all(unix)"));
        assert!(holds("cfg(not(unix, windows))"));
        // `true` and `false` are literals, not cfgs a target sets.
        assert!(holds("cfg(true)"));
        assert!(!holds("cfg(false)"));
        assert!(!holds("cfg(not(true))"));
        assert!(holds("cfg(not(false))"));
    }

    #[test]
    fn a_declaration_only_native_targets_ask_for_is_left_out_on_wasm32() {
        // As `euc_online` has it: `euc_tls` with `client` for native targets only, and the
        // transport's `aead` for every target. `--filter-platform` keeps both declarations.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({}),
                &[("euc_online", false, true, &[])],
                &[],
            )
            .add(
                "euc_online",
                Some("shared"),
                json!({}),
                &[
                    ("euc_tls", false, false, &["client"]),
                    ("euc_transport", false, true, &[]),
                ],
                &[],
            )
            .add(
                "euc_transport",
                Some("shared"),
                json!({}),
                &[("euc_tls", false, false, &["aead"])],
                &[],
            )
            .add(
                "euc_tls",
                Some("shared"),
                json!({"client": ["dep:rustls"], "aead": ["dep:ring"]}),
                &[("rustls", true, false, &[]), ("ring", true, true, &[])],
                &[],
            )
            .add("rustls", None, json!({}), &[], &[])
            .add("ring", None, json!({}), &[], &[]);
        let online = fixture
            .packages
            .iter_mut()
            .find(|p| p["name"] == "euc_online")
            .unwrap();
        online["dependencies"][0]["target"] = json!("cfg(not(target_family = \"wasm\"))");
        let json = fixture.json();
        let builds: &[(&str, &[&str])] = &[("euc_client", &[])];
        assert_eq!(
            check_web_tls(&json, builds).unwrap_err(),
            "euc_client for wasm32 with no default features links rustls, TLS, which a browser \
             build leaves to the page (BUILD-31): euc_client -> euc_online -> euc_tls -> rustls"
        );
        let wasm32 = declared_for(json, WEB_TARGET, &parse_cfgs(WASM32_CFGS));
        assert_eq!(check_web_tls(&wasm32, builds), Ok(1));
    }

    /// The real workspace on its wasm32 resolve: the browser builds pass, `https` would not, and
    /// the browser smoke's fixture game passes `xtask web`'s check while the client with its
    /// defaults is refused.
    #[test]
    fn the_browser_builds_link_no_tls_and_no_async_runtime() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(check_web(&root), Ok(WEB_BUILDS.len()));
        let json = web_metadata(&root).unwrap();
        let err = check_web_tls(&json, &[("euc_client", &["https"])]).unwrap_err();
        for name in NO_WEB_TLS {
            assert!(
                err.contains(&format!("but https links {name}, ")),
                "{name}: {err}"
            );
        }
        assert_eq!(check_web_game(&json, "web_smoke_2d"), Ok(()));
        assert!(check_web_game(&json, "euc_client")
            .unwrap_err()
            .contains("euc_client links rustls for wasm32"));
    }

    #[test]
    fn the_workspace_has_no_server_violations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let (checked, lean, runtime) = check_server(&root).unwrap();
        assert!(
            runtime >= checked,
            "only {runtime} crates checked for a runtime"
        );
        assert!(checked > 20, "only {checked} shared crates");
        assert_eq!(
            lean,
            LEAN.len() + WEB_LEAN.len() + UNFINISHED.len() + SERVER_BUILDS.len()
        );
    }

    /// PLAT-11: gilrs is a macOS-only dependency of `euc_platform` and of nothing else, so a
    /// Linux or Windows build of anything links none. The metadata reports the edge's target.
    #[test]
    fn gilrs_is_a_macos_only_dependency_of_platform() {
        let json = metadata(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut edges = Vec::new();
        for package in json["packages"].as_array().unwrap() {
            let name = package["name"].as_str().unwrap();
            if !name.starts_with("euc_") && name != "xtask" {
                continue;
            }
            for dep in package["dependencies"].as_array().unwrap() {
                if dep["name"] == "gilrs" {
                    edges.push((name.to_string(), dep["target"].as_str().map(String::from)));
                }
            }
        }
        assert_eq!(
            edges,
            [(
                "euc_platform".to_string(),
                Some("cfg(target_os = \"macos\")".to_string())
            )]
        );
    }

    /// A client whose 3D features are optional behind a default `world` feature.
    fn client_workspace(world_default: bool) -> Value {
        let mut fixture = Fixture::new();
        let features = if world_default {
            json!({"default": ["world"], "world": ["dep:euc_lighting"]})
        } else {
            json!({"world": ["dep:euc_lighting"]})
        };
        fixture
            .add(
                "euc_client",
                Some("client"),
                features,
                &[
                    ("euc_lighting", true, true, &[]),
                    ("euc_renderer", false, true, &[]),
                ],
                &[],
            )
            .add(
                "euc_lighting",
                Some("client"),
                json!({}),
                &[("rapier3d", false, true, &[])],
                &[],
            )
            .add("euc_renderer", Some("client"), json!({}), &[], &[])
            .add("rapier3d", None, json!({}), &[], &[]);
        fixture.json()
    }

    /// A shared crate whose `net` feature reaches a runtime, and whose `host` feature turns
    /// `net` on: the server-build rows must see it although no edge asks for either feature.
    fn net_feature_workspace(net_links_runtime: bool) -> Value {
        let mut fixture = Fixture::new();
        let net_dep: &[Dep] = if net_links_runtime {
            &[("tokio", true, true, &[])]
        } else {
            &[("euc_netcode", true, true, &[])]
        };
        fixture
            .add(
                "euc_telemetry",
                Some("shared"),
                json!({"default": [], "net": [if net_links_runtime { "dep:tokio" } else { "dep:euc_netcode" }],
                       "host": ["net"]}),
                net_dep,
                &[],
            )
            .add("euc_netcode", Some("shared"), json!({}), &[], &[])
            .add("tokio", None, json!({}), &[], &[]);
        fixture.json()
    }

    #[test]
    fn a_server_build_with_features_links_no_runtime() {
        let rules: &[(&str, &[&str])] =
            &[("euc_telemetry", &["net"]), ("euc_telemetry", &["host"])];
        let forbidden: Vec<&str> = FORBIDDEN.iter().chain(NO_ASYNC_RUNTIME).copied().collect();
        assert_eq!(
            check_server_builds(&net_feature_workspace(false), rules, &forbidden),
            Ok(2)
        );
        // The shared-crate check alone, with no features of its own, does not see it.
        assert!(check_metadata(&net_feature_workspace(true)).is_ok());
        assert_eq!(
            check_server_builds(&net_feature_workspace(true), rules, &forbidden).unwrap_err(),
            "euc_telemetry as a server builds it (no default features but net) links tokio: \
             euc_telemetry -> tokio\n\
             euc_telemetry as a server builds it (no default features but host) links tokio: \
             euc_telemetry -> tokio"
        );
        let unknown: &[(&str, &[&str])] = &[("euc_telemetry", &["server_host"])];
        assert_eq!(
            check_server_builds(&net_feature_workspace(false), unknown, &forbidden).unwrap_err(),
            "euc_telemetry has no feature \"server_host\""
        );
    }

    #[test]
    fn a_lean_build_without_default_features_links_nothing_forbidden() {
        let rules: &[(&str, &[&str])] = &[("euc_client", &["euc_lighting", "rapier3d"])];
        assert_eq!(check_lean(&client_workspace(true), rules), Ok(1));
    }

    #[test]
    fn a_lean_build_reports_the_path_to_what_it_must_not_link() {
        // `world` is no longer optional: the lighting edge is always on.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({}),
                &[("euc_lighting", false, true, &[])],
                &[],
            )
            .add(
                "euc_lighting",
                Some("client"),
                json!({}),
                &[("rapier3d", false, true, &[])],
                &[],
            )
            .add("rapier3d", None, json!({}), &[], &[]);
        let rules: &[(&str, &[&str])] = &[("euc_client", &["rapier3d"])];
        assert_eq!(
            check_lean(&fixture.json(), rules).unwrap_err(),
            "euc_client without default features links rapier3d: euc_client -> euc_lighting -> rapier3d"
        );
        // The default build may link it.
        assert_eq!(check_lean(&client_workspace(false), rules), Ok(1));
    }

    #[test]
    fn a_lean_build_fails_when_its_own_dev_dependencies_turn_a_feature_on() {
        let rules: &[(&str, &[&str])] = &[("euc_client", &["euc_lighting", "rapier3d"])];
        // A test helper that reaches the client with its defaults, and a self-dev-dependency
        // that asks for `world`: either makes `--all-targets` build the 3D stack.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({"default": ["world"], "world": ["dep:euc_lighting"]}),
                &[("euc_lighting", true, true, &[])],
                &["euc_helper"],
            )
            .add(
                "euc_helper",
                Some("tool"),
                json!({}),
                &[("euc_client", false, true, &[])],
                &[],
            )
            .add("euc_lighting", Some("client"), json!({}), &[], &[]);
        assert_eq!(
            check_lean(&fixture.json(), rules).unwrap_err(),
            "euc_client without default features has \"default\" turned on by a \
             dev-dependency: euc_client -> euc_helper -> euc_client"
        );
        let mut json = client_workspace(true);
        let mut fixture = Fixture {
            packages: json["packages"].as_array().unwrap().clone(),
            nodes: json["resolve"]["nodes"].as_array().unwrap().clone(),
            members: vec!["euc_client#0.1.0".into()],
        };
        fixture.dev_dep("euc_client", "euc_client", true, &["world"]);
        json = fixture.json();
        assert_eq!(
            check_lean(&json, rules).unwrap_err(),
            "euc_client without default features has \"default\", \"world\" turned on by a \
             dev-dependency: euc_client -> euc_client"
        );
        // A dev-dependency that asks for none of the client's features is fine.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({"default": ["world"], "world": ["dep:euc_lighting"]}),
                &[("euc_lighting", true, true, &[])],
                &[],
            )
            .add("euc_lighting", Some("client"), json!({}), &[], &[]);
        fixture.dev_dep("euc_client", "euc_client", false, &[]);
        assert_eq!(check_lean(&fixture.json(), rules), Ok(1));
    }

    #[test]
    fn a_dev_dependency_feature_that_enables_nothing_passes() {
        let rules: &[(&str, &[&str])] = &[("euc_renderer", &["euc_lighting"])];
        let renderer = |fixture: &mut Fixture| {
            fixture
                .add(
                    "euc_renderer",
                    Some("client"),
                    json!({"test-scene": [], "tools": ["dep:euc_lighting", "test-scene"]}),
                    &[("euc_lighting", true, true, &[])],
                    &[],
                )
                .add("euc_lighting", Some("client"), json!({}), &[], &[]);
        };
        // `test-scene = []` turns on nothing, so a self-dev-dependency that asks for it passes.
        let mut fixture = Fixture::new();
        renderer(&mut fixture);
        fixture.dev_dep("euc_renderer", "euc_renderer", false, &["test-scene"]);
        assert_eq!(check_lean(&fixture.json(), rules), Ok(1));
        // `tools` turns on a dependency and another feature, so asking for it still fails.
        let mut fixture = Fixture::new();
        renderer(&mut fixture);
        fixture.dev_dep("euc_renderer", "euc_renderer", false, &["tools"]);
        assert_eq!(
            check_lean(&fixture.json(), rules).unwrap_err(),
            "euc_renderer without default features has \"tools\" turned on by a \
             dev-dependency: euc_renderer -> euc_renderer"
        );
    }

    /// A client whose content crate turns its image importer on through `import`, which the
    /// client asks for on its one edge, and its mesh importer through `mesh`, which `world` asks
    /// for. `target` is the target of the content crate's importer edges.
    fn browser_workspace(target: Value) -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({"world": ["euc_content/mesh"]}),
                &[("euc_content", false, false, &["import"])],
                &[],
            )
            .add(
                "euc_content",
                Some("shared"),
                json!({"import": ["dep:image"], "mesh": ["import", "dep:gltf"]}),
                &[("image", true, true, &[]), ("gltf", true, true, &[])],
                &[],
            )
            .add("image", None, json!({}), &[], &[])
            .add("gltf", None, json!({}), &[], &[]);
        let mut json = fixture.json();
        let content = json["packages"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["name"] == "euc_content")
            .unwrap();
        for dep in content["dependencies"].as_array_mut().unwrap() {
            dep["target"] = target.clone();
        }
        json
    }

    #[test]
    fn a_browser_build_leaves_out_native_only_edges() {
        let rules: &[(&str, &[&str], &[&str])] = &[
            ("euc_client", &[], &["image", "gltf"]),
            ("euc_client", &["world"], &["image", "gltf"]),
        ];
        let json = browser_workspace(json!("cfg(not(target_arch = \"wasm32\"))"));
        assert_eq!(check_web_lean(&json, rules), Ok(2));
        // The lean check follows every target, so it still sees the importer.
        let lean: &[(&str, &[&str])] = &[("euc_client", &["image"])];
        assert_eq!(
            check_lean(&json, lean).unwrap_err(),
            "euc_client without default features links image: euc_client -> euc_content -> image"
        );
    }

    #[test]
    fn a_browser_build_follows_its_features_and_shared_edges() {
        let rules: &[(&str, &[&str], &[&str])] = &[
            ("euc_client", &[], &["image", "gltf"]),
            ("euc_client", &["world"], &["gltf"]),
        ];
        // Edges for every target, or only for WebAssembly, are in a wasm32 build.
        for target in [json!(null), json!("cfg(target_arch = \"wasm32\")")] {
            assert_eq!(
                check_web_lean(&browser_workspace(target), rules).unwrap_err(),
                "euc_client for wasm32 with no default features links image: \
                 euc_client -> euc_content -> image\n\
                 euc_client for wasm32 with no default features but world links gltf: \
                 euc_client -> euc_content -> gltf"
            );
        }
        let missing: &[(&str, &[&str], &[&str])] = &[("euc_nowhere", &[], &[])];
        assert!(check_web_lean(&browser_workspace(json!(null)), missing).is_err());
    }

    #[test]
    fn native_only_targets() {
        assert!(native_only_target("cfg(not(target_arch = \"wasm32\"))"));
        assert!(native_only_target("cfg(not(target_family = \"wasm\"))"));
        assert!(native_only_target(
            "cfg(all(not(target_arch = \"wasm32\"), feature = \"x\"))"
        ));
        // These hold on wasm32-unknown-unknown, or may: the edge is followed.
        assert!(!native_only_target("cfg(not(target_os = \"emscripten\"))"));
        assert!(!native_only_target("cfg(target_arch = \"wasm32\")"));
        assert!(!native_only_target(
            "cfg(any(not(target_arch = \"wasm32\"), unix))"
        ));
        assert!(!native_only_target("cfg(unix)"));
        assert!(!native_only_target("x86_64-pc-windows-msvc"));
    }
}
