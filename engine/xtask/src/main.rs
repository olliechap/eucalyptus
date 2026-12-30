mod affected;
mod agent_code;
mod bench_guard;
mod build;
mod cache;
mod cargo_fuzz;
mod cdp;
mod code_pins;
mod content;
mod cross_build;
mod debug_test;
mod det_math;
mod determinism;
mod direct_commits;
mod doc_lint;
mod feature_tests;
mod filing;
mod fuzz;
mod gpu;
mod graphs;
mod hot;
mod layers;
mod loc_check;
mod loc_cook;
mod loc_lift;
mod lockfile;
mod manifest;
mod mutants;
mod no_default;
mod physics_step;
mod plan;
mod proto;
mod provenance;
mod release;
mod reserve_guard;
mod scratch_guard;
mod server;
mod ship_features;
mod sides;
mod soak;
mod starter;
mod supply_chain;
mod target_guard;
mod test_jobs;
mod wasm_test;
mod web;
mod web_3d;
mod web_budget;
mod web_net;
mod web_net_cluster;
mod web_phone;
mod web_soak;
mod web_static;
mod web_storage;

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("build") => build(args.collect()),
        Some("cache") => cache(args.collect()),
        Some("check-deps") => check_deps(),
        Some("check-lockfile") => check_lockfile(),
        Some("check-server") => check_server(),
        Some("check-supply-chain") => check_supply_chain(),
        Some("check-det-math") => check_det_math(),
        Some("check-code-pins") => check_code_pins(args.next().as_deref()),
        Some("check-test-hooks") => check_test_hooks(),
        Some("check-feature-tests") => check_feature_tests(),
        Some("check-ship-features") => check_ship_features(args.collect()),
        Some("check-graphs") => check_graphs(args.collect()),
        Some("check-settings") => check_settings(args.next()),
        Some("ci") => ci(args.collect()),
        Some("debug-test") => debug_test(),
        Some("web-memory-test") => web_memory_test(),
        Some("test-physics-step") => test_physics_step(),
        Some("determinism") => check_determinism(),
        Some("determinism-net") => check_determinism_net(),
        Some("fuzz") => run_fuzz(args.collect()),
        Some("cargo-fuzz") => run_cargo_fuzz(args.collect()),
        Some("mutants") => run_mutants(args.collect()),
        Some("miri") => miri(args.collect()),
        Some("loom") => loom(args.collect()),
        Some("check-plan") => check_plan(),
        Some("check-provenance") => check_provenance(args.collect()),
        Some("rustdoc") => rustdoc_cmd(args.collect()),
        Some("fuzz-clippy") => fuzz_clippy_cmd(args.collect()),
        Some("loc-keys") => loc_keys(args.collect()),
        Some("loc-check") => loc_check(args.collect()),
        Some("loc-cook") => loc_cook(args.collect()),
        Some("loc-lift") => loc_lift(args.collect()),
        Some("check-hot-reload") => check_hot_reload(args.collect()),
        Some("codegen") => codegen(false),
        Some("hot-build") => hot_build(args.collect()),
        Some("schema") => codegen(true),
        Some("plan") => show_plan(args.collect()),
        Some("package") => package(args.collect()),
        Some("proto") => proto(args.collect()),
        Some("provenance") => verify_provenance(args.collect()),
        Some("release-matrix") => release_matrix(args.collect()),
        Some("repro") => verify(&["repro"], args.collect()),
        Some("budgets-sync") => verify(&["budgets-sync"], args.collect()),
        Some("instr") => verify(&["instr"], args.collect()),
        Some("starter-check") => starter_check(args.collect()),
        Some("soak") => soak(args.collect()),
        Some("test-no-default") => test_no_default(args.collect()),
        Some("web") => web(args.collect()),
        Some("wasm-test") => wasm_test_cmd(),
        Some("affected") => affected_cmd(args.collect()),
        Some("test-jobs") => test_jobs_cmd(args.collect()),
        Some("test-record") => test_record(args.collect()),
        Some("web-storage") => web_storage_cmd(args.collect()),
        Some("web-3d") => web_3d_cmd(args.collect()),
        Some("web-phone") => web_phone_cmd(args.collect()),
        Some("web-net") => web_net_cmd(args.collect()),
        Some("web-soak-child") => web_soak_child_cmd(args.collect()),
        Some("web-budget") => web_budget_cmd(args.collect()),
        _ => {
            eprintln!("Usage: cargo run -p xtask -- build (--profile <name> | --row <name>) [-p <crate>]... [--dry-run] [--time]");
            eprintln!("       {}", cache::USAGE);
            eprintln!("       cargo run -p xtask -- check-deps");
            eprintln!("       cargo run -p xtask -- debug-test");
            eprintln!("       cargo run -p xtask -- web-memory-test");
            eprintln!("       {}", physics_step::USAGE);
            eprintln!("       {}", test_jobs::USAGE);
            eprintln!("       {}", affected::USAGE);
            eprintln!(
                "       cargo run -p xtask -- test-no-default [--build-only <crate>[,<crate>...]]"
            );
            eprintln!(
                "       cargo run -p xtask -- soak net [--transport loopback|udp] [--minutes N] [--clients N] [--seed S] [--flood RATE[:PAYLOAD]] [--scratch]"
            );
            eprintln!("       cargo run -p xtask -- check-test-hooks");
            eprintln!("       cargo run -p xtask -- check-feature-tests");
            eprintln!("       {}", ship_features::USAGE);
            eprintln!("       {}", graphs::USAGE);
            eprintln!("       cargo run -p xtask -- check-lockfile");
            eprintln!("       cargo run -p xtask -- check-server");
            eprintln!("       cargo run -p xtask -- check-supply-chain");
            eprintln!("       cargo run -p xtask -- check-det-math");
            eprintln!("       cargo run -p xtask -- check-code-pins [--list]");
            eprintln!("       cargo run -p xtask -- check-settings [module]");
            eprintln!(
                "       cargo run -p xtask -- ci [--affected [--base <ref>]] [--pipeline <file>] [--allow-missing <tool>] [--shared-target] [--test-jobs <N>] [--resume | --resume-from-stage <name>]"
            );
            eprintln!("       cargo run -p xtask -- determinism");
            eprintln!("       cargo run -p xtask -- determinism-net");
            eprintln!("       {}", fuzz::USAGE);
            eprintln!("       {}", cargo_fuzz::USAGE);
            eprintln!("       {}", mutants::USAGE);
            eprintln!("       cargo run -p xtask -- miri [--base <ref>]");
            eprintln!("       cargo run -p xtask -- loom [--base <ref>] [--always]");
            eprintln!("       cargo run -p xtask -- check-plan");
            eprintln!("       {}", direct_commits::USAGE);
            eprintln!("       {}", doc_lint::RUSTDOC_USAGE);
            eprintln!("       {}", doc_lint::FUZZ_CLIPPY_USAGE);
            eprintln!(
                "       cargo run -p xtask -- loc-keys [--list] [--rust <dir>]... [--strings <dir>]..."
            );
            eprintln!("       {}", loc_check::USAGE);
            eprintln!("       {}", loc_cook::USAGE);
            eprintln!("       {}", loc_lift::USAGE);
            eprintln!("       cargo run -p xtask -- check-hot-reload [-p <crate>]...");
            eprintln!("       cargo run -p xtask -- codegen");
            eprintln!(
                "       cargo run -p xtask -- hot-build -p <plugin crate> [--with <crate>]..."
            );
            eprintln!("       cargo run -p xtask -- schema");
            eprintln!(
                "       cargo run -p xtask -- plan [--ready | --json | --accept-order | --file <ID>] [--allow-review [--ref <ref>]]"
            );
            eprintln!("       cargo run -p xtask -- proto [--check]");
            eprintln!("       cargo run -p xtask -- provenance verify <range>");
            eprintln!("       cargo run -p xtask -- package --game <crate> --out <dir> --key <file> [options]");
            eprintln!("       {}", release::USAGE);
            eprintln!("       cargo run -p xtask -- repro <finding id>");
            eprintln!("       cargo run -p xtask -- budgets-sync [--check | --write]");
            eprintln!(
                "       cargo run -p xtask -- instr [--repeat N] [--out FILE] [--bench PACKAGE:TEST:NAME]..."
            );
            eprintln!("       {}", starter::USAGE);
            eprintln!("       {}", web::USAGE);
            eprintln!("       {}", web_3d::USAGE);
            eprintln!("       {}", web_phone::USAGE);
            eprintln!("       {}", web_net::USAGE);
            eprintln!("       {}", web_soak::USAGE);
            eprintln!("       {}", web_budget::USAGE);
            eprintln!("       cargo run -p xtask -- wasm-test");
            eprintln!(
                "       cargo run -p xtask -- web-storage [--full [--part <dir> [--crates <a,b>] \
                 | --join <dir> [--filed <test,test>]]] [--native] [--out <file>]"
            );
            std::process::exit(2);
        }
    }
}

/// Prints the crates `ci --affected` would test (BUILD-51).
fn affected_cmd(args: Vec<String>) {
    if let Err(err) = affected::print(&workspace_root(), args) {
        eprintln!("affected: {err}");
        std::process::exit(1);
    }
}

/// Runs what `cargo test` would, several test programs at once (BUILD-51).
fn test_jobs_cmd(args: Vec<String>) {
    let root = workspace_root();
    if let Err(err) = test_jobs::run(&root, &target_guard::target_dir(&root), args) {
        eprintln!("test-jobs: {err}");
        std::process::exit(1);
    }
}

/// The runner `test-jobs` has cargo start in each test program's place (BUILD-51).
fn test_record(args: Vec<String>) {
    if let Err(err) = test_jobs::record(args) {
        eprintln!("test-record: {err}");
        std::process::exit(1);
    }
}

/// Builds one profile from `ci/profiles.ron`, or one row of `ci/release-matrix.ron`, after its
/// shipping checks (BUILD-07, BUILD-13).
fn build(args: Vec<String>) {
    let result =
        build::BuildArgs::parse(args).and_then(|args| build::build(&workspace_root(), &args));
    if let Err(err) = result {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

/// Prints the release matrix after its checks (BUILD-13).
fn release_matrix(args: Vec<String>) {
    if let Err(err) = release::run(&workspace_root(), args) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

/// Warm target snapshots and the sccache switch (BUILD-10).
fn cache(args: Vec<String>) {
    if let Err(err) = cache::run(&workspace_root(), args) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

/// Builds a plugin crate's library for a hot reload and reports its build fingerprint
/// (BUILD-09).
fn hot_build(args: Vec<String>) {
    match hot::hot_build(&workspace_root(), args) {
        Ok(report) => {
            println!(
                "hot build {} in {} ms: {}",
                report.package,
                report.build_ms,
                report.library.display()
            );
            println!(
                "abi {} fingerprint {}",
                report.abi_version, report.fingerprint
            );
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// Lints plugin crates for statics, thread-locals and `'static` borrows, which dangle once the
/// library unloads (BUILD-09).
fn check_hot_reload(args: Vec<String>) {
    match hot::check_hot_reload(&workspace_root(), args) {
        Ok(checked) => println!("hot-reload check ok: {checked} plugin crates"),
        Err(err) => {
            eprintln!("{err}");
            eprintln!("hot-reload check failed: plugin crates keep no statics, thread-locals or 'static borrows");
            std::process::exit(1);
        }
    }
}

/// Runs the codegen steps in order, or only the schema export, and writes the freshness stamp
/// when all of them ran (BUILD-09).
fn codegen(schema_only: bool) {
    match hot::codegen(&workspace_root(), hot::codegen_steps(schema_only)) {
        Ok(stamp) => println!(
            "codegen ok: {} steps at {}",
            stamp.steps.len(),
            stamp.commit
        ),
        Err(stamp) => {
            let failed = stamp
                .steps
                .iter()
                .filter(|(_, o)| !matches!(o, euc_build::codegen::CodegenOutcome::Ran { .. }))
                .count();
            eprintln!(
                "codegen failed: {failed} of {} steps did not run",
                stamp.steps.len()
            );
            std::process::exit(1);
        }
    }
}

fn check_deps() {
    let root = workspace_root();
    let checks = [
        ("layer check", layers::check_layers(&root)),
        ("side check", sides::check_sides(&root)),
        (
            "agent code check",
            agent_code::check_agent_code(&root).map(|_| ()),
        ),
        // Every benchmark takes the benches' process-wide guard (VER-26).
        (
            "bench guard check",
            bench_guard::check_bench_guards(&root.join("crates")).map(|_| ()),
        ),
        // No two tests share a scratch folder (VER-35).
        (
            "scratch path check",
            scratch_guard::check_scratch_paths(&root).map(|_| ()),
        ),
        // No decoder reserves for a count it read before checking it (TERR-30).
        (
            "reservation check",
            reserve_guard::check_reservations(&root).map(|_| ()),
        ),
        // No game content in the engine (BUILD-26), over the whole repository.
        (
            "content check",
            content::check_content(&root.join("..")).map(|_| ()),
        ),
        // Two localisation ids with one key, or a bad id, fails the build (REFL-06).
        ("loc key check", loc_key_scan(&root, &[], &[]).map(|_| ())),
        // The string tables' lint over the engine's fixture tables (UI-11).
        ("loc check", loc_check::check_fixtures(&root)),
    ];
    let mut failed = false;
    for (name, result) in checks {
        match result {
            Ok(()) => println!("{name} ok"),
            Err(err) => {
                eprintln!("{err}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}

/// The engine's localisation ids, plus those under `rust` and `strings` folders a caller adds
/// (a game's), checked as one key space (REFL-06). The error names every collision and bad id.
fn loc_key_scan(
    root: &std::path::Path,
    rust: &[std::path::PathBuf],
    strings: &[std::path::PathBuf],
) -> Result<euc_knowledge::loc_ids::LocIdScan, String> {
    let read = |what: &std::path::Path, err: std::io::Error| {
        format!("loc key check: could not read {}: {err}", what.display())
    };
    let mut scan = euc_knowledge::loc_ids::scan_engine(root).map_err(|e| read(root, e))?;
    for dir in rust {
        scan.scan_rust(dir, dir).map_err(|e| read(dir, e))?;
    }
    for dir in strings {
        scan.scan_tables(dir, dir).map_err(|e| read(dir, e))?;
    }
    if scan.is_ok() {
        return Ok(scan);
    }
    let mut lines = scan.problems();
    lines.push(format!("loc key check failed: {scan}"));
    Err(lines.join("\n"))
}

/// `xtask loc-keys`: runs the localisation key check and, with `--list`, prints every id with
/// its key and first origin in key order, then the dynamic sites the check could not hash.
fn loc_keys(args: Vec<String>) {
    let mut list = false;
    let mut rust = Vec::new();
    let mut strings = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--list", next) => {
                list = true;
                if let Some(next) = next {
                    eprintln!("loc-keys: unknown argument {next}");
                    std::process::exit(2);
                }
            }
            ("--rust", Some(dir)) => rust.push(std::path::PathBuf::from(dir)),
            ("--strings", Some(dir)) => strings.push(std::path::PathBuf::from(dir)),
            (other, _) => {
                eprintln!("loc-keys: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    match loc_key_scan(&workspace_root(), &rust, &strings) {
        Ok(scan) => {
            if list {
                for (key, site) in scan.keys.iter() {
                    println!("{key} {} {}", site.id, site.origin);
                }
                for site in &scan.dynamic_sites {
                    println!("dynamic {site}");
                }
            }
            println!("loc key check ok: {scan}");
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// `xtask loc-lift` (UI-47): moves literal UI text into the source string table.
fn loc_lift(args: Vec<String>) {
    let result = loc_lift::Args::parse(args).and_then(|args| {
        let report = loc_lift::run(&args)?;
        Ok((args, report))
    });
    match result {
        Ok((args, report)) => {
            for (id, text) in &report.strings {
                println!("{id}: {text}");
            }
            for site in &report.left {
                println!("left for you, built with format!: {site}");
            }
            for path in &report.wrote {
                println!("wrote {}", path.display());
            }
            println!(
                "loc lift: {} texts, {} ids, {} left{}",
                report.lifted,
                report.strings.len(),
                report.left.len(),
                if args.write {
                    ""
                } else {
                    "; pass --write to change the files"
                }
            );
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    }
}

/// `xtask loc-check` (UI-11): lints a game's string tables and exits 1 on any error.
fn loc_check(args: Vec<String>) {
    let result = loc_check::Args::parse(args).and_then(|args| loc_check::run(&args));
    match result {
        Ok(report) => {
            for issue in &report.issues {
                println!("{issue}");
            }
            if report.errors() > 0 {
                eprintln!("loc check failed: {}", loc_check::summary(&report));
                std::process::exit(1);
            }
            println!("loc check ok: {}", loc_check::summary(&report));
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    }
}

/// `xtask loc-cook` (UI-34): cooks a game's string tables, and exits 1, writing nothing, on any
/// lint error.
fn loc_cook(args: Vec<String>) {
    match loc_cook::Args::parse(args).and_then(|args| loc_cook::run(&args)) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
        }
        Err(err) => {
            eprintln!("{}", err.text);
            std::process::exit(err.code);
        }
    }
}

/// `cargo test` for the debug-sensitive crates with the profiles' own debug setting, in a target
/// directory of its own that is deleted afterwards (BUILD-20, `debug_test`).
fn debug_test() {
    let root = workspace_root();
    let target = debug_test::target_dir(&target_guard::target_dir(&root));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    println!(
        "debug-test: {} with the profiles' debug setting, in {} (deleted afterwards)",
        euc_build::DEBUG_SENSITIVE_CRATES.join(", "),
        target.display()
    );
    let result = debug_test::run_and_clean(&target, || {
        debug_test::command(&cargo, &root, &target)
            .status()
            .map(|status| status.success())
            .map_err(|err| format!("could not start cargo: {err}"))
    });
    match result {
        Ok(()) => println!("debug-test ok, and {} is removed", target.display()),
        Err(err) => {
            eprintln!("debug-test: {err}");
            std::process::exit(1);
        }
    }
}

/// The tests that check the browser build's memory ranges natively, under
/// `--cfg euc_web_memory` (WPART-38): `euc_world`'s cell arenas, where a cell's reserve is the
/// web cap. In a target directory of its own (`<target>/web-memory`), so the flag does not
/// rebuild the workspace's.
const WEB_MEMORY_TESTS: &[&[&str]] = &[&["-p", "euc_world", "--test", "cell_arenas"]];

fn web_memory_test() {
    let root = workspace_root();
    let target = target_guard::target_dir(&root).join("web-memory");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for args in WEB_MEMORY_TESTS {
        println!(
            "web-memory-test: cargo test {} under --cfg euc_web_memory, in {}",
            args.join(" "),
            target.display()
        );
        let ok = std::process::Command::new(&cargo)
            .current_dir(&root)
            .arg("test")
            .args(*args)
            .env("RUSTFLAGS", "--cfg euc_web_memory")
            .env("CARGO_TARGET_DIR", &target)
            // A target of its own: built without debug info, so it costs the disk little.
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env("CARGO_PROFILE_TEST_DEBUG", "0")
            .status()
            .is_ok_and(|status| status.success());
        if !ok {
            eprintln!(
                "web-memory-test: cargo test {} failed under --cfg euc_web_memory",
                args.join(" ")
            );
            std::process::exit(1);
        }
    }
    println!("web-memory-test ok");
}

/// The suites that depend on how bodies are moved, on the backend's physics step (PHYS-11c, `physics_step`).
fn test_physics_step() {
    if let Err(err) = physics_step::run(&workspace_root()) {
        eprintln!("test-physics-step: {err}");
        std::process::exit(1);
    }
}

/// Builds and runs every workspace crate's tests without its default features, one crate at a
/// time; the crates `--build-only` names are only built (BUILD-34, `no_default`).
fn test_no_default(args: Vec<String>) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    match no_default::check(&workspace_root(), &cargo, &args) {
        Ok(line) => println!("{line}"),
        Err(err) => {
            eprintln!("test-no-default: {err}");
            std::process::exit(1);
        }
    }
}

/// Fails when a shared or server crate links window, GPU, audio-device or gamepad code, or a
/// client or tool crate (README §7.1 rule 5), or when a lean build (a crate with no default
/// features, `server::LEAN`) links what it must not (KERN-16), or when a browser build
/// (`server::WEB_BUILDS`) links TLS or an async runtime on wasm32 (BUILD-31).
/// Shared and server crates call `euc_math::det`, not the platform's transcendentals (VER-41).
/// Every place a plugin's code or data can be held outside the world is classified in
/// `ci/code-pins/allow.ron` (SCRIPT-32); `--list` prints the unclassified ones as rows.
fn check_code_pins(flag: Option<&str>) {
    let root = workspace_root();
    let result = if flag == Some("--list") {
        code_pins::list_unclassified(&root)
    } else {
        code_pins::check_code_pins(&root)
    };
    match result {
        Ok(summary) => print!(
            "{summary}{}",
            if flag == Some("--list") { "" } else { "\n" }
        ),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn check_det_math() {
    match det_math::check_det_math(&workspace_root()) {
        Ok(summary) => println!("{summary}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn check_server() {
    let root = workspace_root();
    let native = server::check_server(&root);
    // The browser builds on their own wasm32 resolve: no TLS, no async runtime (BUILD-31).
    let web = server::check_web(&root);
    // Every triple of the release matrix on its own resolve (BUILD-18).
    let release = server::check_release(&root);
    match (native, web, release) {
        (Ok((checked, lean, runtime)), Ok(web), Ok(triples)) => println!(
            "server check ok: {checked} shared and server crates link no presentation code, \
             {lean} lean builds link nothing they must not, {runtime} shared, server and \
             client crates link no async runtime but a client's AccessKit, {web} browser \
             builds link no TLS and no async runtime on wasm32, {triples} shipping triples pass the server and \
             async-runtime checks on their own resolve, and {} unfinished features are held off by default",
            server::UNFINISHED.len()
        ),
        (native, web, release) => {
            for err in [native.err(), web.err(), release.err()].into_iter().flatten() {
                eprintln!("{err}");
            }
            eprintln!("server check failed: shared and server crates must build without presentation code, lean builds without what they leave out, and browser builds without TLS or an async runtime");
            std::process::exit(1);
        }
    }
}

/// Regenerates `euc_online`'s protobuf wire code and field lock from its protos, or with
/// `--check` fails when the checked-in files are not what the protos give, or a released field
/// number was removed without `reserved` (ONLN-01).
fn proto(args: Vec<String>) {
    let check = match args.as_slice() {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => {
            eprintln!("Usage: cargo run -p xtask -- proto [--check]");
            std::process::exit(2);
        }
    };
    match proto::run(&workspace_root(), check) {
        Ok(outcome) if check && !outcome.changed.is_empty() => {
            for path in &outcome.changed {
                eprintln!("{} is not what the protos give", path.display());
            }
            eprintln!("proto check failed: run `cargo run -p xtask -- proto`");
            std::process::exit(1);
        }
        Ok(outcome) => println!(
            "proto {}: {} files, {} locked fields{}",
            if check { "check ok" } else { "ok" },
            outcome.files,
            outcome.lock_entries,
            if check || outcome.changed.is_empty() {
                String::new()
            } else {
                format!(", wrote {}", outcome.changed.len())
            }
        ),
        Err(err) => {
            eprintln!("{err}");
            eprintln!("proto failed");
            std::process::exit(1);
        }
    }
}

/// Runs the headless world twice in lockstep and fails when the runs differ, naming the first
/// divergent tick; then checks the deliberately non-deterministic fixture is caught (VER-01).
fn check_determinism() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let root = workspace_root();
    let target = target_guard::target_dir(&root);
    match determinism::run(&cargo, &root, &target) {
        Ok(verdict) => println!("{verdict}"),
        Err(err) => {
            eprintln!("{err}");
            eprintln!("ci: determinism failed");
            std::process::exit(1);
        }
    }
}

/// The networked scene's and the hooked replay's comparison across two builds (VER-14,
/// REPL-45): the nightly half of the determinism step.
fn check_determinism_net() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let root = workspace_root();
    let target = target_guard::target_dir(&root);
    let result = cross_build::ticks(&root.join("..")).and_then(|ticks| {
        let mut runner = cross_build::Cargo {
            cargo: &cargo,
            root: &root,
        };
        cross_build::check(
            &mut runner,
            &target,
            &[cross_build::NET, cross_build::REPLAY],
            &[],
            false,
            ticks,
        )
    });
    match result {
        Ok(verdict) => println!("{verdict}"),
        Err(err) => {
            eprintln!("{err}");
            eprintln!("ci: determinism-net failed");
            std::process::exit(1);
        }
    }
}

/// The nightly that runs Miri: the one place it is pinned (MEM-10).
const MIRI_TOOLCHAIN: &str = "nightly-2026-11-01";

/// `rustup run MIRI_TOOLCHAIN cargo <args>`, without the outer cargo's toolchain.
fn miri_cargo(args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("rustup");
    command
        .args(["run", MIRI_TOOLCHAIN, "cargo"])
        .args(args)
        .current_dir(workspace_root())
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTC")
        .env_remove("CARGO");
    command
}

/// Whether Miri on [`MIRI_TOOLCHAIN`] is installed.
fn miri_installed() -> bool {
    miri_cargo(&["miri", "--version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether the change since `base` touches `euc_memory`, `euc_kernel` (whose scoped jobs erase a
/// lifetime, KERN-03), `euc_ecs`'s chunk storage (ECS-29) or the Miri pin, so the Miri step may
/// not be skipped (MEM-10 review, R4). Uncommitted changes count. When git cannot tell, it must
/// run. The decision is [`miri_required_by`], over what git said.
fn miri_required(base: &str) -> bool {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(workspace_root())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let Some(fork) = git(&["merge-base", base, "HEAD"]) else {
        return true;
    };
    let fork = fork.trim();
    let files = git(&["diff", "--name-only", fork]);
    let pin = git(&["diff", fork, "--", "xtask/src/main.rs"]);
    miri_required_by(files.as_deref(), pin.as_deref())
}

/// Paths whose change makes the Miri step required: the allocator, the kernel's scoped jobs,
/// and `euc_ecs`'s chunk storage, the only `unsafe` under the ECS (ECS-29).
const MIRI_PATHS: &[&str] = &[
    "engine/crates/core/euc_memory/",
    "engine/crates/core/euc_kernel/src/",
    "engine/crates/core/euc_ecs/src/chunk.rs",
    "engine/crates/core/euc_ecs/src/storage.rs",
];

/// [`miri_required`]'s decision over the changed files (`git diff --name-only`) and xtask's
/// `main.rs` diff, each `None` when git could not give it: then it must run (MEM-17).
fn miri_required_by(files: Option<&str>, pin_diff: Option<&str>) -> bool {
    let Some(files) = files else {
        return true;
    };
    if files
        .lines()
        .any(|f| MIRI_PATHS.iter().any(|path| f.starts_with(path)))
    {
        return true;
    }
    pin_diff.is_none_or(|diff| {
        diff.lines().any(|l| {
            (l.starts_with('+') || l.starts_with('-')) && l.contains("MIRI_TOOLCHAIN: &str")
        })
    })
}

/// How to install the pinned Miri.
fn miri_install_hint() -> String {
    format!("rustup toolchain install {MIRI_TOOLCHAIN} --profile minimal --component miri,rust-src")
}

/// Runs `euc_memory`'s library tests under Miri on [`MIRI_TOOLCHAIN`], the only check that sees
/// the global allocator's header arithmetic go wrong, then `euc_kernel`'s scoped-job tests
/// (every test in `scope.rs`, and `scopes_work_in_every_mode`), whose jobs borrow the caller's
/// stack through an erased lifetime (KERN-03), then `euc_ecs`'s chunk tests (ECS-29). With that
/// Miri missing it fails when the change since `--base` (default `origin/main`) touches one of
/// [`MIRI_PATHS`] or the pin, and otherwise says it did not run; `ci` records that as a skipped
/// step.
fn miri(args: Vec<String>) {
    let mut base = "origin/main".to_string();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--base" => base = args.next().unwrap_or(base),
            other => {
                eprintln!("miri: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    if !miri_installed() {
        if miri_required(&base) {
            eprintln!(
                "miri: this change touches euc_memory, euc_kernel or the Miri pin, so Miri on {MIRI_TOOLCHAIN} must run, and it is not installed"
            );
            eprintln!("({})", miri_install_hint());
            std::process::exit(1);
        }
        println!("Miri on {MIRI_TOOLCHAIN} is not installed, so the Miri tests were not run");
        println!("({})", miri_install_hint());
        return;
    }
    let ok = miri_cargo(&["miri", "test", "-p", "euc_memory", "--lib"])
        .status()
        .is_ok_and(|status| status.success());
    if !ok {
        eprintln!("ci: euc_memory failed under Miri");
        std::process::exit(1);
    }
    let ok = miri_cargo(&[
        "miri",
        "test",
        "-p",
        "euc_kernel",
        "--lib",
        "--",
        // Every test in `scope.rs`, and the one in `lib.rs` that runs scopes in every mode,
        // and the code pin registry's (SCRIPT-31).
        "scope::",
        "scopes_work_in_every_mode",
        "code_pin::",
        // The pool's deque and record arena (KERN-11a).
        "deque::",
        "arena::",
    ])
    .status()
    .is_ok_and(|status| status.success());
    if !ok {
        eprintln!("ci: euc_kernel's scoped jobs or code pins failed under Miri");
        std::process::exit(1);
    }
    // `chunk.rs` is the only `unsafe` under the ECS (ECS-29).
    let ok = miri_cargo(&["miri", "test", "-p", "euc_ecs", "--lib", "--", "chunk::"])
        .status()
        .is_ok_and(|status| status.success());
    if !ok {
        eprintln!("ci: euc_ecs's chunk storage failed under Miri");
        std::process::exit(1);
    }
    // The browser build's whole-block ranges (placeholder base, block taken at the first
    // commit, refused takes, drops before any commit), on the Miri heap (MEM-20).
    let ok = miri_cargo(&[
        "miri",
        "test",
        "-p",
        "euc_memory",
        "--lib",
        "--",
        "whole_block",
        "a_web_cell",
    ])
    .env("RUSTFLAGS", "--cfg euc_web_memory")
    .status()
    .is_ok_and(|status| status.success());
    if !ok {
        eprintln!("ci: euc_memory's browser ranges failed under Miri");
        std::process::exit(1);
    }
}

/// Paths whose change makes the loom step run the job pool's models (KERN-11a): the pool's
/// lock-free files and the models themselves.
const LOOM_PATHS: &[&str] = &[
    "engine/crates/core/euc_kernel/src/sync.rs",
    "engine/crates/core/euc_kernel/src/deque.rs",
    "engine/crates/core/euc_kernel/src/arena.rs",
    "engine/crates/core/euc_kernel/src/park.rs",
    "engine/crates/core/euc_kernel/src/counter.rs",
    "engine/crates/core/euc_kernel/tests/loom_",
];

/// Whether the change (`git diff --name-only`, `None` when git could not give it) needs the loom
/// models run: it touches one of [`LOOM_PATHS`], or git could not tell.
fn loom_required_by(files: Option<&str>) -> bool {
    files.is_none_or(|files| {
        files
            .lines()
            .any(|f| LOOM_PATHS.iter().any(|path| f.starts_with(path)))
    })
}

/// Runs the job pool's loom models (`euc_kernel`'s `tests/loom_*.rs`) in a `--cfg loom`
/// release build, in a target directory of its own (`target/loom`) so the flag does not
/// rebuild the main one, when the change since `--base` (default `origin/main`; uncommitted
/// changes count) touches [`LOOM_PATHS`] or git cannot tell, or always with `--always`.
/// Otherwise it says it did not run. loom is a dependency that always builds, so there is no
/// `--allow-missing loom` (KERN-11a).
fn loom(args: Vec<String>) {
    let mut base = "origin/main".to_string();
    let mut always = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--base" => base = args.next().unwrap_or(base),
            "--always" => always = true,
            other => {
                eprintln!("loom: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let root = workspace_root();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // Committed and uncommitted changes since the fork point, and new files not yet added.
    let files = git(&["merge-base", &base, "HEAD"])
        .and_then(|fork| git(&["diff", "--name-only", fork.trim()]))
        .zip(git(&[
            "ls-files",
            "--others",
            "--exclude-standard",
            "--full-name",
        ]))
        .map(|(changed, untracked)| changed + &untracked);
    if !always && !loom_required_by(files.as_deref()) {
        println!(
            "loom: no change to the job pool's lock-free files since {base}, so the loom models were not run"
        );
        return;
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let ok = std::process::Command::new(cargo)
        .args(["test", "-p", "euc_kernel", "--release", "--test", "loom_*"])
        .env("RUSTFLAGS", "--cfg loom")
        .env("CARGO_TARGET_DIR", root.join("target/loom"))
        .current_dir(&root)
        .status()
        .is_ok_and(|status| status.success());
    if !ok {
        eprintln!("ci: euc_kernel's loom models failed");
        std::process::exit(1);
    }
}

/// Runs the pre-merge pipeline, `ci/pre-merge.ron`, in its order and stops at the first step
/// that fails, so a change can be checked on this machine when CI cannot run. A step that needs
/// a cargo tool that is missing (cargo-deny, or one older than 0.20) fails the run, unless
/// `--allow-missing <tool>` skips it; the last line names every skipped step (BUILD-19). With `--affected` and
/// `build.affected_tests` on, tests run only for the crates the change since `--base` (default
/// `origin/main`) reaches. The report is written to `target/ci/report.json`. A target directory
/// that another checkout last ran `ci` in is refused, since cargo could link that checkout's
/// crates (NETC-27, `target_guard`); `--shared-target` runs anyway and says so.
///
/// VER-47: on a clean tree, each step that passes is recorded in `target/ci/stages.json`,
/// stamped with HEAD and the tree, and each step's output is also kept in
/// `target/ci/logs/<run>/`. `--resume` skips the steps already passed at the same stamp and
/// options and runs the rest from the first that has not; `--resume-from-stage <name>` runs
/// from that step, when every step before it has passed. A resume at another HEAD or tree, on a
/// dirty tree, or with other options is refused. The last line of a resumed run says so and
/// names the logs of the steps it did not run again.
///
/// BUILD-51: `--test-jobs <N>` runs the `affected` test step's programs N at a time
/// ([`test_jobs`]); the last line says so. It is part of the run's options, so a resume must
/// give it again.
fn ci(args: Vec<String>) {
    use euc_build::resume::{
        ci_options, log_name, resume_plan, resumed_note, CiStamp, ResumeFrom, StageRecord,
        LOGS_DIR, STAGES_PATH,
    };
    use euc_build::{
        run_pipeline, CiPipeline, CiSettings, CiStep, StepOutcome, StepStatus, PRE_MERGE,
    };

    let root = workspace_root();
    let mut affected_flag = false;
    let mut base = "origin/main".to_string();
    let mut file = PRE_MERGE.to_string();
    // Tools a step `requires` that this run may go without (BUILD-19): `--allow-missing deny`.
    let mut allow_missing: Vec<String> = Vec::new();
    // NETC-27: a target directory another checkout built into is refused unless this is set.
    let mut shared_target = false;
    let mut resume: Option<ResumeFrom> = None;
    let mut test_jobs: Option<usize> = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--affected" => affected_flag = true,
            "--allow-missing" => match args.next() {
                Some(tools) => allow_missing.extend(tools.split(',').map(str::to_string)),
                None => {
                    eprintln!("ci: --allow-missing needs a tool, such as deny");
                    std::process::exit(2);
                }
            },
            "--base" => base = args.next().unwrap_or(base),
            "--pipeline" => file = args.next().unwrap_or(file),
            "--shared-target" => shared_target = true,
            "--test-jobs" => match test_jobs::parse_jobs(&args.next().unwrap_or_default()) {
                Ok(jobs) => test_jobs = Some(jobs),
                Err(err) => {
                    eprintln!("ci: --test-jobs: {err}");
                    std::process::exit(2);
                }
            },
            "--resume" => resume = Some(ResumeFrom::FirstNotPassed),
            "--resume-from-stage" => match args.next() {
                Some(name) => resume = Some(ResumeFrom::Stage(name)),
                None => {
                    eprintln!("ci: --resume-from-stage needs a step name");
                    std::process::exit(2);
                }
            },
            other => {
                eprintln!("ci: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let target = target_guard::target_dir(&root);
    if let Err(err) = target_guard::claim(&target, &root) {
        if !shared_target {
            eprintln!("ci: {err}");
            std::process::exit(1);
        }
        println!("ci: --shared-target: {err}");
    }
    let pipeline = match CiPipeline::load(&root, &file) {
        Ok(pipeline) => pipeline,
        Err(err) => {
            eprintln!("ci: {err}");
            std::process::exit(1);
        }
    };
    let settings = CiSettings::load(&root.join(".."));
    let git_out = |args: &[&str]| -> String {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default()
    };
    // VER-47: what this run checks, and the steps an earlier run passed at the same stamp. The
    // affected base is recorded by the commit it resolves to now (VER-53).
    let options = if affected_flag {
        let commit = git_out(&["rev-parse", "--verify", &format!("{base}^{{commit}}")]);
        if commit.trim().is_empty() {
            eprintln!("ci: --base {base} does not resolve to a commit");
            std::process::exit(1);
        }
        ci_options(Some((&base, &commit)), &allow_missing, test_jobs)
    } else {
        ci_options(None, &allow_missing, test_jobs)
    };
    let stamp = CiStamp::new(
        &git_out(&["rev-parse", "HEAD"]),
        &git_out(&["rev-parse", "HEAD^{tree}"]),
        &git_out(&["status", "--porcelain"]),
    );
    let stages_path = root.join(STAGES_PATH);
    let (mut record, plan) = match (&resume, &stamp) {
        (Some(from), Ok(stamp)) => {
            let record = std::fs::read_to_string(&stages_path)
                .map_err(|_| format!("no step record at {STAGES_PATH}"))
                .and_then(|text| StageRecord::from_json(&text));
            match record.and_then(|record| {
                resume_plan(&pipeline, &record, stamp, &options, from).map(|plan| (record, plan))
            }) {
                Ok((record, plan)) => (Some(record), plan),
                Err(err) => {
                    eprintln!("ci: cannot resume: {err}");
                    std::process::exit(1);
                }
            }
        }
        (Some(_), Err(err)) => {
            eprintln!("ci: cannot resume: {err}");
            std::process::exit(1);
        }
        (None, Ok(stamp)) => (
            Some(StageRecord::new(&pipeline.id, stamp.clone(), &options)),
            vec![None; pipeline.steps.len()],
        ),
        (None, Err(err)) => {
            println!("ci: {err}; nothing is recorded for --resume");
            (None, vec![None; pipeline.steps.len()])
        }
    };
    let write_record = |record: &StageRecord| {
        if let Some(dir) = stages_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(err) = std::fs::write(&stages_path, record.to_json()) {
            eprintln!("ci: could not write {STAGES_PATH}: {err}");
        }
    };
    if let Some(record) = &record {
        write_record(record);
    }
    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let logs = format!("{LOGS_DIR}/{run_id}");
    let skipped_earlier: Vec<_> = plan.iter().flatten().cloned().collect();
    let mut affected_note = None;
    let mut ran_side_by_side = false;
    let affected = if affected_flag && settings.affected_tests {
        match affected::select(&root, &base) {
            Ok(Some(set)) => {
                println!("affected crates since {base}: {}", set.len());
                affected_note = Some(affected::tested(&root, &base, &set));
                Some(set)
            }
            Ok(None) => {
                println!("the change reaches the toolchain, the whole workspace or the check itself: testing all crates");
                None
            }
            Err(err) => {
                println!("could not tell what changed ({err}): testing all crates");
                None
            }
        }
    } else {
        if affected_flag {
            println!("build.affected_tests is off: testing all crates");
        }
        None
    };
    let exe = std::env::current_exe().unwrap_or_else(|_| "xtask".into());
    // VER-21: with a Vulkan driver installed, a GPU test that finds no adapter fails.
    let driver = gpu::vulkan_driver();
    let caller_set = std::env::var(gpu::REQUIRE_GPU_VAR).ok();
    let (require_gpu, why) = gpu::require_gpu(caller_set.as_deref(), driver.as_deref());
    println!("ci: {why}");
    // BUILD-40 and BUILD-44: where GPU tests must run on a Vulkan driver, the Khronos
    // validation layer must be on for them, unless `--allow-missing vk-validation`, which the
    // last line names. RHI-40: a layer older than 1.4.304 races itself across threads, so on
    // one every step runs its tests one at a time, which the last line also names.
    let validation = gpu::validation(
        caller_set.as_deref(),
        driver.as_deref(),
        gpu::validation_layer().as_ref(),
        allow_missing.iter().any(|t| t == gpu::ALLOW_NO_VALIDATION),
    );
    if let Some(line) = validation.line() {
        println!("ci: {line}");
    }
    if validation == gpu::Validation::Refused {
        eprintln!("ci: the Vulkan validation layer is missing");
        std::process::exit(1);
    }
    let serial_reason = validation.serial_reason();
    let serial_tests = serial_reason.is_some();
    // BUILD-20: the report says whether this run had debug info, since a debug-off run can pass
    // where a debug-on build fails; the "test with debug info" step covers the crates where
    // that matters.
    let [dev_var, test_var] = euc_build::DEBUG_VARS;
    let debug = euc_build::debug_setting(
        std::env::var(dev_var).ok().as_deref(),
        std::env::var(test_var).ok().as_deref(),
    );
    println!("ci: {debug}");
    let mut report = run_pipeline(&pipeline, &mut |step| {
        let index = pipeline
            .steps
            .iter()
            .position(|s| s.name == step.name)
            .unwrap_or(0);
        if let Some(Some(earlier)) = plan.get(index) {
            println!(
                "== {} (passed at this stamp, log {})",
                step.name, earlier.log
            );
            return StepOutcome::resumed(earlier.log.clone());
        }
        println!("== {}", step.name);
        // A missing tool fails the run unless this run allows it (BUILD-19); an old cargo-deny
        // counts as missing.
        if let Some(tool) = &step.requires
            && let Some(why) =
                euc_build::tool_missing(tool, cargo_output(&[tool, "--version"]).as_deref())
        {
            let hint = euc_build::install_hint(tool);
            if allow_missing.iter().any(|t| t == tool) {
                println!(
                    "cargo-{tool}: {why}, so {} was not run (--allow-missing {tool})",
                    step.name
                );
                println!("({hint})");
                return StepOutcome::skipped(why);
            }
            println!("cargo-{tool}: {why}, and {} must run", step.name);
            println!("({hint}; or pass --allow-missing {tool} to skip it and say so)");
            return StepOutcome::failed(format!("cargo-{tool}: {why}"), 0);
        }
        // The browser smokes (`web`, and `web-3d`, VER-32) need a Chromium, the wasm32 target,
        // clang and the pinned wasm-bindgen-cli: missing ones fail it unless
        // `--allow-missing chromium` (VER-31).
        if let CiStep::Xtask(xtask_args) = &step.step
            && plays_a_page(xtask_args)
            && let Some(why) = web::smoke_missing(&root)
        {
            if allow_missing.iter().any(|t| t == "chromium") {
                println!(
                    "{why}, so {} was not run (--allow-missing chromium)",
                    step.name
                );
                return StepOutcome::skipped(why);
            }
            println!("{why}, and {} must run", step.name);
            println!("(CONTRIBUTING.md says how to install them; or pass --allow-missing chromium to skip it and say so)");
            if xtask_args.first().map(String::as_str) == Some("web") {
                println!("({})", web::NO_BROWSER_HINT);
            }
            return StepOutcome::failed(why, 0);
        }
        // The wasm-only tests need node, the wasm32 target and the pinned
        // wasm-bindgen-test-runner: missing ones fail it unless `--allow-missing wasm-test`
        // (BUILD-33).
        if let CiStep::Xtask(xtask_args) = &step.step
            && xtask_args.first().map(String::as_str) == Some("wasm-test")
            && let Some(why) = wasm_test::missing(&root)
        {
            if allow_missing.iter().any(|t| t == "wasm-test") {
                println!(
                    "{why}, so {} was not run (--allow-missing wasm-test)",
                    step.name
                );
                return StepOutcome::skipped(why);
            }
            println!("{why}, and {} must run", step.name);
            println!("(CONTRIBUTING.md says how to install them; or pass --allow-missing wasm-test to skip it and say so)");
            return StepOutcome::failed(why, 0);
        }
        // The Miri step needs a pinned nightly: skipped, and recorded so, when it is missing
        // and the change cannot reach what Miri checks; failed when it can (R4).
        if let CiStep::Xtask(xtask_args) = &step.step
            && xtask_args.first().map(String::as_str) == Some("miri")
            && !miri_installed()
        {
            if miri_required(&base) {
                println!(
                    "this change touches euc_memory, euc_kernel or the Miri pin, and Miri on {MIRI_TOOLCHAIN} is not installed"
                );
                println!("({})", miri_install_hint());
                return StepOutcome::failed(
                    format!("Miri on {MIRI_TOOLCHAIN} is not installed"),
                    0,
                );
            }
            println!(
                "Miri on {MIRI_TOOLCHAIN} is not installed, so {} was not run",
                step.name
            );
            println!("({})", miri_install_hint());
            return StepOutcome::skipped(format!("Miri on {MIRI_TOOLCHAIN} is not installed"));
        }
        let started = std::time::Instant::now();
        let limit = step.time_limit(&settings);
        let cargo_bin = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = match &step.step {
            CiStep::Cargo(cargo_args) => {
                let mut cargo_args = cargo_args.clone();
                if let (true, Some(crates)) = (step.affected, &affected) {
                    if crates.is_empty() {
                        return StepOutcome::skipped("no crate changed");
                    }
                    let rest = cargo_args.split_off(cargo_args.len().min(1));
                    for name in crates {
                        cargo_args.extend(["-p".to_string(), name.clone()]);
                    }
                    cargo_args.extend(rest);
                }
                let side_by_side = test_jobs
                    .filter(|_| step.affected)
                    .and_then(|jobs| test_jobs::step_args(&cargo_args, jobs));
                match side_by_side {
                    Some(xtask_args) => {
                        ran_side_by_side = true;
                        let mut command = std::process::Command::new(&exe);
                        command.args(xtask_args);
                        command
                    }
                    None => {
                        let mut command = std::process::Command::new(&cargo_bin);
                        command.args(cargo_args);
                        command
                    }
                }
            }
            CiStep::Xtask(xtask_args) => {
                let mut command = std::process::Command::new(&exe);
                command.args(xtask_args);
                // A variable of the caller's own would leave tests out.
                command.env_remove(physics_step::CRATES_VAR);
                if let Some(crates) = &affected {
                    let names: Vec<&str> = crates.iter().map(String::as_str).collect();
                    command.env(physics_step::CRATES_VAR, names.join(","));
                }
                if let Some(jobs) = test_jobs {
                    command.env(physics_step::JOBS_VAR, jobs.to_string());
                }
                command
            }
            CiStep::Verify(verify_args) => {
                let mut command = std::process::Command::new(&cargo_bin);
                command
                    .args(["run", "-q", "-p", "euc_verify", "--bin", "euc-verify", "--"])
                    .args(verify_args);
                command
            }
            CiStep::Package(package_args) => {
                let mut command = std::process::Command::new(&exe);
                command.arg("package").args(package_args);
                command
            }
        };
        command.current_dir(&root);
        // Which physics step is tested is the pipeline's to say.
        command.env_remove(physics_step::STEP);
        command.env_remove("EUC_PHYSICS_DETECTION");
        if require_gpu {
            command.env(gpu::REQUIRE_GPU_VAR, "1");
        }
        if serial_tests {
            command.env(gpu::TEST_THREADS_VAR, "1");
        }
        let elapsed = |started: std::time::Instant| started.elapsed().as_millis() as u64;
        let log = format!("{logs}/{}", log_name(index, &step.name));
        let outcome = match run_with_limit(&mut command, limit, Some(&root.join(&log))) {
            Ok(true) => StepOutcome::passed(elapsed(started)),
            Ok(false) => StepOutcome::failed("exited with an error", elapsed(started)),
            Err(err) => StepOutcome::failed(err, elapsed(started)),
        };
        if outcome.status == StepStatus::Passed
            && let Some(record) = record.as_mut()
        {
            record.pass(&step.name, &log, outcome.duration_ms);
            write_record(record);
        }
        outcome
    });
    report.debug = debug;
    report.tests_serial = serial_reason;
    report.affected = affected_note;
    report.test_jobs = test_jobs.filter(|_| ran_side_by_side);
    if validation == gpu::Validation::Allowed {
        report.skipped_checks.push(format!(
            "Vulkan validation layer, not installed (--allow-missing {})",
            gpu::ALLOW_NO_VALIDATION
        ));
    }
    if let (Some(_), Ok(stamp)) = (&resume, &stamp) {
        report.resumed = Some(resumed_note(stamp, &skipped_earlier));
    }
    let path = root.join(euc_build::REPORT_PATH);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(err) = std::fs::write(&path, report.to_json()) {
        eprintln!("ci: could not write {}: {err}", path.display());
    }
    if let Some(failed) = report.failed_step() {
        eprintln!("ci: {} failed", failed.name);
        std::process::exit(1);
    }
    println!("{}", report.ok_line());
}

/// Runs `command` to the end, or stops it at `limit`. True when it succeeded. With `log`, its
/// output also goes to that file as it is printed (VER-47).
fn run_with_limit(
    command: &mut std::process::Command,
    limit: Option<std::time::Duration>,
    log: Option<&std::path::Path>,
) -> Result<bool, String> {
    use std::io::{Read, Write};
    let file = log.and_then(|path| {
        path.parent().map(std::fs::create_dir_all);
        std::fs::File::create(path).ok()
    });
    let file = file.map(|file| std::sync::Arc::new(std::sync::Mutex::new(file)));
    if file.is_some() {
        command
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    // Each stream is copied to the terminal and the log as it comes.
    let mut tees = Vec::new();
    if let Some(file) = &file {
        fn tee(
            mut from: impl Read + Send + 'static,
            to_err: bool,
            file: std::sync::Arc<std::sync::Mutex<std::fs::File>>,
        ) -> std::thread::JoinHandle<()> {
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                while let Ok(n) = from.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if to_err {
                        let _ = std::io::stderr().write_all(&buf[..n]);
                    } else {
                        let _ = std::io::stdout().write_all(&buf[..n]);
                    }
                    if let Ok(mut file) = file.lock() {
                        let _ = file.write_all(&buf[..n]);
                    }
                }
            })
        }
        if let Some(out) = child.stdout.take() {
            tees.push(tee(out, false, std::sync::Arc::clone(file)));
        }
        if let Some(err) = child.stderr.take() {
            tees.push(tee(err, true, std::sync::Arc::clone(file)));
        }
    }
    let finish = |tees: Vec<std::thread::JoinHandle<()>>| {
        for tee in tees {
            let _ = tee.join();
        }
    };
    let Some(limit) = limit else {
        let status = child.wait().map(|status| status.success());
        finish(tees);
        return status.map_err(|e| e.to_string());
    };
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            finish(tees);
            return Ok(status.success());
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            // Not joined: a process the step started may still hold the pipes.
            drop(tees);
            return Err(format!("stopped after {} min", limit.as_secs() / 60));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// What `cargo <args>` printed, when it ran and succeeded.
fn cargo_output(args: &[&str]) -> Option<String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(args)
        .current_dir(workspace_root())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Checks every module's settings file, the rules between them, any saved values and the
/// new-game questions file. With a module name, prints only that module's problems.
fn check_settings(module: Option<String>) {
    let project = workspace_root().join("..");
    let report = match euc_knowledge::settings::check(&project) {
        Ok(report) => report,
        Err(err) => {
            eprintln!("could not read the settings: {err}");
            std::process::exit(1);
        }
    };
    let in_scope = |name: &String| module.as_ref().is_none_or(|wanted| name == wanted);
    // SET-13: a live setting read only by other modules' crates is fine; name who reads it.
    for read in report
        .reads
        .iter()
        .filter(|read| read.outside && in_scope(&read.module))
    {
        println!(
            "{}: {}: read outside its module by {}",
            read.module,
            read.key,
            read.readers.join(", ")
        );
    }
    let problems: Vec<_> = report
        .problems
        .into_iter()
        .filter(|problem| in_scope(&problem.module))
        .collect();
    for problem in &problems {
        eprintln!("{problem}");
    }
    let catalogue = euc_knowledge::settings::load_catalogue(&project)
        .map(|loaded| loaded.catalogue)
        .unwrap_or_default();
    let live = catalogue.settings().filter(|(_, s)| s.live).count();
    let rules = catalogue.rules().count();
    let answer_sets = euc_knowledge::new_game::NewGame::load(&project)
        .map(|game| euc_knowledge::new_game::combinations(&game.data).len())
        .unwrap_or(0);
    if problems.is_empty() {
        println!(
            "settings check ok: {} settings in {} modules, {live} live, {rules} rules, {answer_sets} new-game answer sets",
            catalogue.len(),
            catalogue.modules().len()
        );
    } else {
        eprintln!("{} settings problems", problems.len());
        std::process::exit(1);
    }
}

/// Checks that `Cargo.lock` is committed and matches what Cargo resolves (BUILD-17).
fn check_lockfile() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    match lockfile::check(&workspace_root(), &cargo) {
        Ok(notes) => {
            for note in notes {
                println!("{note}");
            }
            println!("lockfile ok");
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// Checks that every third-party crate version is recorded in the cargo-vet store as the policy
/// allows (BUILD-48).
fn check_supply_chain() {
    let engine = workspace_root();
    match supply_chain::check(&engine, &engine.join(".."), supply_chain::BASELINE_HASH) {
        Ok(summary) => println!(
            "supply chain check ok: {} third-party packages, {} exemptions (nobody audited these; {} in the baseline), {} audits",
            summary.locked, summary.exemptions, summary.baseline, summary.audits
        ),
        Err(problems) => {
            for problem in &problems {
                eprintln!("{problem}");
            }
            eprintln!("{} supply chain problems", problems.len());
            std::process::exit(1);
        }
    }
}

/// Reads the work packages in `docs/game-engine/build/` and exits non-zero on any problem.
fn check_plan() {
    let packages = load_plan();
    let mut problems = plan::check(&packages);
    problems.extend(pipeline_limit_problems());
    if problems.is_empty() {
        println!("build plan ok: {} work packages", packages.len());
    } else {
        for problem in &problems {
            eprintln!("{problem}");
        }
        eprintln!("{} build plan problems", problems.len());
        std::process::exit(1);
    }
}

/// VER-48: every pipeline's `run --all` and `run --only` verify steps have a time limit that
/// covers their gates' `timeout_s` plus a build margin, so a new gate cannot silently overrun its
/// step.
fn pipeline_limit_problems() -> Vec<String> {
    use euc_build::{step_limit_problems, CiPipeline, CiSettings, GateTime, NIGHTLY, PRE_MERGE};
    let workspace = workspace_root();
    let gates = match GateTime::load(&workspace.join("..")) {
        Ok(gates) => gates,
        Err(err) => return vec![err],
    };
    let settings = CiSettings::load(&workspace.join(".."));
    let mut problems = Vec::new();
    for path in [PRE_MERGE, NIGHTLY] {
        match CiPipeline::load(&workspace, path) {
            Ok(pipeline) => problems.extend(step_limit_problems(&pipeline, &gates, &settings)),
            Err(err) => problems.push(err),
        }
    }
    problems
}

/// Prints the build plan: a summary by milestone, the packages ready to start (`--ready`), the
/// whole plan as JSON for the Gantt chart (`--json`), or the `review` packages in the order to mark
/// them `done` (`--accept-order`); or files a board task for a ready package (`--file <ID>`).
/// `--allow-review` makes `--ready` and `--file` read every status from `origin/main` (or
/// `--ref <ref>`) and count a dependency at `review` there, naming it as provisional.
fn show_plan(args: Vec<String>) {
    let packages = load_plan();
    let mut rest: Vec<&str> = Vec::new();
    let mut allow_review = false;
    let mut git_ref: Option<String> = None;
    let mut args = args.iter();
    let usage = |why: &str| -> ! {
        eprintln!("{why}");
        std::process::exit(2);
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--allow-review" => allow_review = true,
            "--ref" => match args.next() {
                Some(r) => git_ref = Some(r.clone()),
                None => usage("--ref needs a git ref, such as origin/main"),
            },
            other => rest.push(other),
        }
    }
    let action = rest.first().copied();
    if allow_review && !matches!(action, Some("--ready" | "--file")) {
        usage("--allow-review goes with --ready or --file <ID>");
    }
    if git_ref.is_some() && !allow_review {
        usage("--ref goes with --allow-review");
    }
    let root = workspace_root().join("..");
    let merged = allow_review.then(|| {
        let git_ref = git_ref.as_deref().unwrap_or("origin/main");
        match plan::load_at_ref(&root, git_ref) {
            Ok(merged) => merged,
            Err(err) => {
                eprintln!("could not read the build plan at {git_ref}: {err}");
                std::process::exit(1);
            }
        }
    });
    let line = |wp: &plan::WorkPackage| {
        let outline = if wp.outline {
            "  [outline: expand first]"
        } else {
            ""
        };
        println!(
            "{:<10} {:<4} {:<3} {}  ({}){outline}",
            wp.id, wp.milestone, wp.size, wp.title, wp.spec
        );
    };
    match action {
        None => print!("{}", plan::summary(&packages)),
        Some("--ready") => match &merged {
            None => plan::ready(&packages).into_iter().for_each(line),
            Some(merged) => {
                println!("statuses from {}", merged.describe());
                for ready in plan::ready_provisional(&packages, merged) {
                    line(ready.wp);
                    for dep in &ready.provisional {
                        println!("           provisional on {} (review)", dep.id);
                    }
                    for (id, check) in &ready.checks {
                        println!("             person check still open on {id}: {check}");
                    }
                }
            }
        },
        Some("--json") => println!("{}", plan::to_json(&packages)),
        Some("--accept-order") => {
            let accept = plan::accept_order(&packages);
            for a in &accept.order {
                let wp = a.wp;
                println!(
                    "{:<10} {:<4} {:>3} dependents  {}  ({})",
                    wp.id, wp.milestone, a.dependents, wp.title, wp.spec
                );
                for check in &wp.person_checks {
                    println!("           person check still open: {check}");
                }
            }
            if !accept.held.is_empty() {
                println!("held: a dependency is not done or review");
                for (wp, why) in &accept.held {
                    println!("{:<10} {:<4} {why}  ({})", wp.id, wp.milestone, wp.spec);
                }
            }
        }
        Some("--file") => {
            let Some(id) = rest.get(1) else {
                usage(
                    "usage: cargo run -p xtask -- plan --file <ID> [--allow-review [--ref <ref>]]",
                );
            };
            let readme = std::fs::read_to_string(root.join(plan::BUILD_DIR).join("README.md"))
                .unwrap_or_default();
            let store = euc_agents::TaskStore::for_project(&root);
            match filing::file_task(
                &store,
                &packages,
                merged.as_ref(),
                &readme,
                id,
                "xtask plan --file",
            ) {
                Ok(task) => println!("filed T-{}: {}", task.id, task.title),
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }
        Some(other) => usage(&format!(
            "unknown option {other}; use --ready, --json, --accept-order or --file <ID>"
        )),
    }
}

/// Lists each commit on a range with its provenance trailers (`Task:`, `Harness:`, `Gates:`).
/// A commit with none is reported as having no provenance; malformed trailers fail.
fn verify_provenance(args: Vec<String>) {
    let [verb, range] = args.as_slice() else {
        eprintln!("usage: cargo run -p xtask -- provenance verify <range>");
        std::process::exit(2);
    };
    if verb != "verify" {
        eprintln!("unknown provenance action {verb}; use verify");
        std::process::exit(2);
    }
    match provenance::verify(&workspace_root(), range) {
        Ok(commits) => {
            let (text, ok) = provenance::report(&commits);
            print!("{text}");
            if !ok {
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// BUILD-32: every commit on main after the recorded base came through a pull request, is a
/// docs-only done-sweep marking commit, or is listed in `reviews/direct-commits.ron`. With
/// `--wp <ID>`, also fails when a commit that builds the work package waits for its
/// retro-review, so a done sweep does not list it for marking.
fn check_provenance(args: Vec<String>) {
    let repo = workspace_root().join("..");
    let mut git_ref = None;
    let mut wp = None;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--ref" => git_ref = it.next(),
            "--wp" => wp = it.next(),
            _ => {
                eprintln!("usage: {}", direct_commits::USAGE);
                std::process::exit(2);
            }
        }
    }
    let git_ref = git_ref.unwrap_or_else(|| direct_commits::default_ref(&repo));
    let report = match direct_commits::check(&repo, &git_ref) {
        Ok(report) => report,
        Err(err) => {
            eprintln!("check-provenance: {err}");
            std::process::exit(1);
        }
    };
    print!("{}", report.text());
    let mut ok = report.ok();
    if let Some(wp) = wp {
        let building = report.building(&wp);
        let unreviewed: Vec<_> = building.iter().filter(|c| !c.route.reviewed()).collect();
        if unreviewed.is_empty() {
            println!(
                "{wp}: {} building commits after the base, each reviewed",
                building.len()
            );
        } else {
            for c in &unreviewed {
                println!(
                    "{wp}: {} is not reviewed ({}); do not list {wp} for marking",
                    &c.sha[..10],
                    c.subject
                );
            }
            ok = false;
        }
    }
    if !ok {
        std::process::exit(1);
    }
}

/// BUILD-36: the workspace's docs with rustdoc warnings as errors, and the crates whose own
/// default features hide a broken link documented alone.
fn rustdoc_cmd(args: Vec<String>) {
    let result = doc_lint::manifest_arg(&args, &workspace_root().join("Cargo.toml"))
        .and_then(|manifest| doc_lint::rustdoc(&manifest, doc_lint::DOCUMENTED_ALONE, None));
    match result {
        Ok(()) => println!("rustdoc ok"),
        Err(err) => {
            eprintln!("rustdoc: {err}");
            std::process::exit(1);
        }
    }
}

/// BUILD-36: clippy over the fuzz workspace, with the engine's toolchain.
fn fuzz_clippy_cmd(args: Vec<String>) {
    let result = doc_lint::manifest_arg(&args, &workspace_root().join("fuzz/Cargo.toml"))
        .and_then(|manifest| doc_lint::fuzz_clippy(&manifest, None));
    match result {
        Ok(()) => println!("fuzz clippy ok"),
        Err(err) => {
            eprintln!("fuzz-clippy: {err}");
            std::process::exit(1);
        }
    }
}

fn load_plan() -> Vec<plan::WorkPackage> {
    match plan::load(&workspace_root().join("..")) {
        Ok(packages) => packages,
        Err(err) => {
            eprintln!("could not read the build plan: {err}");
            std::process::exit(1);
        }
    }
}

/// Builds the packer in release and runs `euc-package package` with the given arguments, in
/// this folder so relative paths stay as typed. `euc-package help` lists the options.
fn package(mut args: Vec<String>) {
    if !args
        .iter()
        .any(|arg| arg == "--engine" || arg.starts_with("--engine="))
    {
        args.push("--engine".into());
        args.push(workspace_root().display().to_string());
    }
    // The game's build turns on no dev-only or test-only feature (BUILD-24), checked before the
    // packer builds or packs it; a server image proves its own features (PKG-18).
    if let Some(check) = ship_features::package_args(&args) {
        match ship_features::check(&workspace_root(), &check) {
            Ok(line) => println!("{line}"),
            Err(err) => {
                eprintln!("package: {err}");
                std::process::exit(1);
            }
        }
        // Its compiled graphs are fresh (SCRIPT-24): a shipped game never falls back to the
        // interpreter for a graph whose code is missing or stale.
        let graphs = graphs::Args {
            manifest: check.manifest.clone(),
            packages: check.packages.clone(),
        };
        match graphs::check(&workspace_root(), &graphs, false) {
            Ok(line) => println!("{line}"),
            Err(err) => {
                eprintln!("package: {err}");
                std::process::exit(1);
            }
        }
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["run", "-q", "--release", "--manifest-path"])
        .arg(workspace_root().join("Cargo.toml"))
        .args(["-p", "euc_package", "--bin", "euc-package", "--", "package"])
        .args(&args)
        .status();
    match status {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("could not run cargo: {err}");
            std::process::exit(1);
        }
    }
}

/// Runs `euc-verify <command> <args>` from the verification crate, in this folder, and exits
/// with its code. xtask stays light: the verification code builds only when it is asked for.
fn verify(command: &[&str], args: Vec<String>) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["run", "-q", "--manifest-path"])
        .arg(workspace_root().join("Cargo.toml"))
        .args(["-p", "euc_verify", "--bin", "euc-verify", "--"])
        .args(command)
        .args(&args)
        .status();
    match status {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => {
            eprintln!("could not run cargo: {err}");
            std::process::exit(1);
        }
    }
}

/// `soak net [--minutes N] [--clients N] [--seed S]`: the deterministic net soak (VER-05), run
/// by `euc_verify_bots`' `net-soak` in the profile xtask itself was built in, so the nightly
/// gate's `cargo run --release -p xtask -- soak net` runs the soak optimised in the release
/// target the perf gate already builds.
/// The nightly fuzz run over every crate's `tests/fuzz.rs` (VER-07).
fn run_fuzz(args: Vec<String>) {
    let result = fuzz::FuzzArgs::parse(args).and_then(|args| fuzz::fuzz(&workspace_root(), &args));
    match result {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// The nightly coverage-guided run over `engine/fuzz` (VER-45).
fn run_cargo_fuzz(args: Vec<String>) {
    let result = cargo_fuzz::Args::parse(args)
        .and_then(|args| cargo_fuzz::cargo_fuzz(&workspace_root(), &args));
    match result {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// The nightly mutation run over the code a day's changes touched (VER-37).
fn run_mutants(args: Vec<String>) {
    let result = mutants::MutantsArgs::parse(args)
        .and_then(|args| mutants::mutants(&workspace_root(), &args));
    match result {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn soak(args: Vec<String>) {
    let Some((kind, rest)) = args.split_first() else {
        eprintln!("usage: cargo run -p xtask -- soak net [--transport loopback|udp] [net-soak's arguments]");
        std::process::exit(2);
    };
    if kind != "net" {
        eprintln!("unknown soak {kind}; use net");
        std::process::exit(2);
    }
    match soak::soak(&workspace_root(), rest) {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// No session host's normal build has the test-hooks tap; net-soak's has no tools below it
/// (MCP-23 L7, #446 review).
fn check_test_hooks() {
    if let Err(err) = soak::check_test_hooks(&workspace_root()) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

/// Every `[[test]]` target with `required-features` is run by a step of `ci/pre-merge.ron`
/// (BUILD-37).
fn check_feature_tests() {
    match feature_tests::check(&workspace_root()) {
        Ok(line) => println!("{line}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// A shipped build of a game, in this workspace or the game's own (`--manifest-path`), turns
/// on no dev-only or test-only feature of an engine or workspace crate (BUILD-24).
fn check_ship_features(args: Vec<String>) {
    let result = ship_features::Args::parse(args)
        .and_then(|args| ship_features::check(&workspace_root(), &args));
    match result {
        Ok(line) => println!("{line}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// A shipped crate's compiled graphs are fresh: emitted from their current sources at this
/// engine's back end version (SCRIPT-24).
fn check_graphs(args: Vec<String>) {
    let result =
        graphs::Args::parse(args).and_then(|args| graphs::check(&workspace_root(), &args, true));
    match result {
        Ok(line) => println!("{line}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// Builds and tests a starter template against the engine working tree (MCP-21).
fn starter_check(args: Vec<String>) {
    let args = match starter::Args::parse(args) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    match starter::run(&workspace_root(), &args) {
        Ok(starter::Outcome::Passed) => println!("starter-check {}: ok", args.template),
        Ok(starter::Outcome::Skipped(why)) => println!("{why}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// Builds a game for the browser into a folder, and with `--serve` serves it on loopback
/// (BUILD-30); with `--package`, writes its web release and serves or smokes that (PKG-24).
fn web(args: Vec<String>) {
    let root = workspace_root();
    let mut args = match web::Args::parse(args) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    args.resolve(&root, &target_guard::target_dir(&root));
    if args.smoke.is_some() {
        // The no-browser smoke needs no Chromium (VER-55); a browser smoke without one names it.
        let missing = if args.no_browser {
            web::smoke_missing_for(&root, false)
        } else {
            web::smoke_missing_with_hint(&root)
        };
        if let Some(missing) = missing {
            eprintln!("web smoke: {missing}");
            std::process::exit(1);
        }
    }
    let built = match web::run(&root, &args) {
        Ok(built) => built,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    };
    println!("web: built {}", built.dir.display());
    for (name, len) in &built.files {
        println!("  {name:<14} {:>10.1} KiB", *len as f64 / 1024.0);
    }
    // With --package, the web release is what is served and smoked (PKG-24).
    let site = match &args.package {
        Some(release) => {
            if let Err(err) = web::package(&root, &args, &built, release) {
                eprintln!("{err}");
                std::process::exit(1);
            }
            release.clone()
        }
        None => built.dir.clone(),
    };
    // A game's own page is checked without a browser in either mode (VER-57); the browser
    // smoke still plays the page xtask writes.
    if let Some(page) = &args.page {
        match web_static::check_page(page) {
            Ok(check) => {
                println!("{}", check.line(page));
                for warning in &check.warnings {
                    println!("  warning: {warning}");
                }
                let built_module = fs_canon(&built.dir.join("game.js"));
                if fs_canon(&check.module) != built_module {
                    println!(
                        "  note: the page loads {}, not this build's {}",
                        check.module.display(),
                        built.dir.join("game.js").display()
                    );
                }
            }
            Err(err) => {
                eprintln!(
                    "web page: {} does not hold together:\n{err}",
                    page.display()
                );
                std::process::exit(1);
            }
        }
    }
    if args.smoke.is_some() && args.no_browser {
        match web_static::check_site(&site) {
            Ok(check) => {
                println!("{}", check.line());
                for warning in &check.warnings {
                    println!("  warning: {warning}");
                }
            }
            Err(err) => {
                eprintln!(
                    "web smoke (no browser): {} does not hold together:\n{err}",
                    site.display()
                );
                std::process::exit(1);
            }
        }
    } else if let Some(shot) = &args.smoke {
        let adapter;
        match web::smoke(&site, shot, args.fixture) {
            Ok(smoke) => {
                adapter = smoke.adapter.clone();
                for warning in &smoke.warnings {
                    println!("  page warning: {warning}");
                }
                println!(
                    "web smoke ok: {} and {} (webgl2), {} and {} (webgpu)",
                    smoke.shot.display(),
                    smoke.resized.display(),
                    smoke.webgpu.display(),
                    smoke.webgpu_resized.display()
                );
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
        if args.fixture {
            web_smoke_golden(&root, shot, adapter.as_deref());
        }
    }
    if let Some(port) = args.serve
        && let Err(err) = web::serve(&site, port, args.listen)
    {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

/// `path` canonicalised, or as it is when it cannot be.
fn fs_canon(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Compares the fixture's smoke screenshot with its golden by FLIP at the verify settings'
/// thresholds (`euc-verify flip`), a hardware adapter's at the hardware ones (VER-43). The golden is approved (VER-36), so a missing one fails and
/// names its path.
fn web_smoke_golden(root: &std::path::Path, shot: &std::path::Path, adapter: Option<&str>) {
    let golden = root.join(web::FIXTURE_GOLDEN);
    if let Err(why) = web::golden_present(&golden, shot) {
        eprintln!("web smoke: {why}");
        std::process::exit(1);
    }
    // The sizes are read here, so a size mismatch is never reported as "the screenshot differs"
    // (the #907 review's R1).
    let size = |path: &std::path::Path| {
        image::image_dimensions(path).unwrap_or_else(|err| {
            eprintln!("web smoke: cannot read {}: {err}", path.display());
            std::process::exit(1);
        })
    };
    let limits = match web::golden_verdict(
        adapter,
        size(shot),
        size(&golden),
        cfg!(target_os = "linux"),
        web::smoke_switches_overridden(),
    ) {
        web::GoldenVerdict::Compare(limits) => limits,
        web::GoldenVerdict::Skip(why) => {
            println!("web smoke: {why}");
            return;
        }
        web::GoldenVerdict::Fail(why) => {
            eprintln!("web smoke: {why}");
            std::process::exit(1);
        }
    };
    let hardware = limits == web::GoldenLimits::Hardware;
    if hardware {
        // The golden is SwiftShader's; a GPU is held to limits of its own (VER-43).
        println!(
            "web smoke: the golden compared on {} within the hardware limits (verify.golden.hardware_image_*)",
            adapter.unwrap_or_default().trim_start_matches("euc: gpu adapter ").trim()
        );
    }
    if !flip_passes(root, &golden, shot, hardware) {
        eprintln!(
            "web smoke: the screenshot differs from {}",
            web::FIXTURE_GOLDEN
        );
        std::process::exit(1);
    }
}

/// `xtask wasm-test` (BUILD-33): the browser build's own tests, in node.
/// No new pipeline over WebGPU's 8 storage buffers per stage (VER-42, `web_storage`).
fn web_storage_cmd(args: Vec<String>) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let result = web_storage::Args::parse(args)
        .and_then(|args| web_storage::run(&workspace_root(), &cargo, &args));
    match result {
        Ok(line) => println!("{line}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// Whether an `Xtask` ci step plays a page in headless Chromium, so needs the browser smoke's
/// tools (VER-31, VER-32).
fn plays_a_page(xtask_args: &[String]) -> bool {
    let web = matches!(
        xtask_args.first().map(String::as_str),
        Some("web" | "web-3d" | "web-net")
    ) && !xtask_args.iter().any(|arg| arg == "--no-browser");
    // VER-34: a net soak with browser clients.
    let web_soak = xtask_args.first().map(String::as_str) == Some("soak")
        && xtask_args.iter().any(|a| a == "--web-clients");
    web || web_soak
}

/// `xtask web-net` (KERN-45): a browser client joins a dedicated server through the WebTransport
/// gateway in headless Chromium.
fn web_net_cmd(args: Vec<String>) {
    let root = workspace_root();
    let parsed = match web_net::parse(&args, &target_guard::target_dir(&root)) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    let out = parsed.out;
    if let Some(missing) = web::smoke_missing(&root) {
        if parsed.allow_missing {
            println!("web net: {missing}, so it was not run (--allow-missing chromium)");
            return;
        }
        eprintln!("web net: {missing}");
        std::process::exit(1);
    }
    if parsed.cluster {
        match web_net_cluster::run(&root, &out) {
            Ok(run) => println!("{}", run.last_line()),
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
        return;
    }
    match web_net::run(&root, &out) {
        Ok(run) => println!("{}", run.last_line()),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

/// `xtask web-soak-child` (VER-34): one browser client of a mixed net soak, started by the soak's
/// host, never by hand.
fn web_soak_child_cmd(args: Vec<String>) {
    let parsed = match web_soak::parse(&args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if let Err(err) = web_soak::child(&parsed) {
        eprintln!("web-soak-child: {err}");
        std::process::exit(1);
    }
}

/// `xtask web-budget` (VER-52): a web build's load, frame, memory and download figures in
/// desktop Chrome against web-play.md's targets. It never gates: it exits 1 only when a run
/// itself failed.
fn web_budget_cmd(args: Vec<String>) {
    let args = match web_budget::parse(&args) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    let root = workspace_root();
    let project = root.join("..");
    match web_budget::run(&project, &args, &target_guard::target_dir(&root)) {
        Ok(outcome) => {
            for line in &outcome.summary {
                println!("web budget: {line}");
            }
            println!(
                "web budget: report {}",
                outcome.dir.join("report.json").display()
            );
            if let Some(why) = outcome.failed {
                eprintln!("{why}");
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("web budget: {err}");
            std::process::exit(1);
        }
    }
}

/// Whether `euc-verify flip` holds `shot` to `golden` within `verify.golden.image_*`, or within
/// `verify.golden.hardware_image_*` when `hardware`.
fn flip_passes(
    root: &std::path::Path,
    golden: &std::path::Path,
    shot: &std::path::Path,
    hardware: bool,
) -> bool {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut flip = std::process::Command::new(cargo);
    flip.args([
        "run",
        "-q",
        "-p",
        "euc_verify",
        "--bin",
        "euc-verify",
        "--",
        "flip",
    ])
    .arg(golden)
    .arg(shot);
    if hardware {
        flip.arg("--hardware");
    }
    flip.current_dir(root)
        .status()
        .is_ok_and(|status| status.success())
}

/// VER-75: builds the page that times 3D on a phone, then plays it once or serves it.
fn web_phone_cmd(args: Vec<String>) {
    let root = workspace_root();
    let fail = |err: String| -> ! {
        eprintln!("{err}");
        std::process::exit(1);
    };
    let args = match web_phone::parse(&args, &target_guard::target_dir(&root)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if args.smoke.is_some()
        && let Some(missing) = web::smoke_missing(&root)
    {
        fail(format!("web phone: {missing}"));
    }
    let build = web::Args {
        manifest_path: root.join(web_phone::FIXTURE),
        out: args.out,
        ..web::Args::default()
    };
    let built = web::run(&root, &build)
        .and_then(|built| web_phone::write_page(&root, &built.dir).map(|()| built))
        .unwrap_or_else(|err| fail(err));
    println!("web: built {}", built.dir.display());
    if let Some(shot) = &args.smoke {
        web_phone::smoke(&built.dir, shot).unwrap_or_else(|err| fail(err));
    }
    if let Some((port, address)) = args.serve {
        web::serve(&built.dir, port, address).unwrap_or_else(|err| fail(err));
    }
}

/// VER-32: builds the 3D fixture for the web and plays it on WebGPU in headless Chromium.
fn web_3d_cmd(args: Vec<String>) {
    let root = workspace_root();
    let (out, shot) = match web_3d::parse(&args, &target_guard::target_dir(&root)) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if let Some(missing) = web::smoke_missing(&root) {
        eprintln!("web smoke 3d: {missing}");
        std::process::exit(1);
    }
    let args = web::Args {
        manifest_path: root.join(web_3d::FIXTURE_3D),
        out,
        ..web::Args::default()
    };
    let built = match web::run(&root, &args) {
        Ok(built) => built,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    };
    println!("web: built {}", built.dir.display());
    match web_3d::smoke(&built.dir, &shot) {
        Ok(smoke) => {
            println!(
                "web smoke 3d ok: {} ({}), console {}",
                smoke.shot.display(),
                if smoke.shot_drawn { "drawn" } else { "blank" },
                smoke.console.display()
            );
            // The screenshot against the approved golden (VER-49).
            let golden = root.join(web_3d::GOLDEN_3D);
            let size = |path: &std::path::Path| {
                image::image_dimensions(path)
                    .map_err(|err| format!("cannot read {}: {err}", path.display()))
            };
            let adapter =
                (smoke.adapter != web_3d::UNNAMED_ADAPTER).then_some(smoke.adapter.as_str());
            let check = size(&smoke.shot).and_then(|shot_size| {
                web_3d::golden_check(
                    &golden,
                    &smoke.shot,
                    smoke.shot_drawn,
                    shot_size,
                    || size(&golden),
                    adapter,
                    cfg!(target_os = "linux"),
                    web::smoke_switches_overridden(),
                )
            });
            match check {
                Ok(web_3d::GoldenCheck3d::Compare) => {}
                Ok(web_3d::GoldenCheck3d::Skip(line)) => {
                    println!("web smoke 3d: {line}");
                    return;
                }
                Err(why) => {
                    eprintln!("web smoke 3d: {why}");
                    std::process::exit(1);
                }
            }
            if !flip_passes(&root, &golden, &smoke.shot, false) {
                eprintln!(
                    "web smoke 3d: the screenshot {} differs from {}",
                    smoke.shot.display(),
                    web_3d::GOLDEN_3D
                );
                std::process::exit(1);
            }
            println!("{}", web_3d::last_line());
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn wasm_test_cmd() {
    match wasm_test::run(&workspace_root()) {
        Ok(passed) => println!(
            "wasm-test ok: {passed} tests passed on {}",
            wasm_test::TARGET
        ),
        Err(err) => {
            eprintln!("wasm-test: {err}");
            std::process::exit(1);
        }
    }
}

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[cfg(test)]
mod browser_step_tests {
    use super::plays_a_page;

    /// VER-32 (reviews/ver32-protected-signoff.md C2): both browser smokes need the browser's
    /// tools, so a missing Chromium fails either step unless `--allow-missing chromium`.
    #[test]
    fn both_browser_smokes_need_the_browser_tools() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(plays_a_page(&args(&["web", "--smoke"])));
        assert!(plays_a_page(&args(&["web", "--smoke", "--package"])));
        assert!(plays_a_page(&args(&["web-3d"])));
        assert!(plays_a_page(&args(&["web-net"])));
        // VER-55: the no-browser smoke plays nothing.
        assert!(!plays_a_page(&args(&["web", "--smoke", "--no-browser"])));
        // VER-34's nightly soak with a browser client; a soak without one plays no page.
        assert!(plays_a_page(&args(&["soak", "net", "--web-clients", "1"])));
        assert!(!plays_a_page(&args(&["soak", "net", "--transport", "udp"])));
        for other in [
            &["web-storage", "--full"][..],
            &["wasm-test"],
            &["determinism-net"],
            &[],
        ] {
            assert!(!plays_a_page(&args(other)), "{other:?}");
        }
    }
}

#[cfg(test)]
mod loom_tests {
    use super::loom_required_by;

    /// KERN-11a: the loom step runs for the pool's lock-free files and its models, and when git
    /// cannot tell.
    #[test]
    fn the_loom_step_runs_for_the_pools_sync_files() {
        for file in [
            "engine/crates/core/euc_kernel/src/deque.rs",
            "engine/crates/core/euc_kernel/src/arena.rs",
            "engine/crates/core/euc_kernel/src/sync.rs",
            "engine/crates/core/euc_kernel/tests/loom_deque.rs",
        ] {
            assert!(loom_required_by(Some(file)), "{file}");
        }
        for file in [
            "engine/crates/core/euc_kernel/src/scope.rs",
            "engine/crates/core/euc_kernel/tests/scope_alloc.rs",
            "docs/game-engine/modules/core/runtime-kernel.md",
        ] {
            assert!(!loom_required_by(Some(file)), "{file}");
        }
        assert!(loom_required_by(None));
    }
}

#[cfg(test)]
mod miri_tests {
    use super::miri_required_by;

    /// MEM-17: the Miri step's skip-or-fail rule.
    #[test]
    fn the_miri_step_is_required_for_its_paths_the_pin_and_an_unknown_diff() {
        let none = Some("");
        for file in [
            "engine/crates/core/euc_memory/src/global.rs",
            "engine/crates/core/euc_kernel/src/scope.rs",
            "engine/crates/core/euc_ecs/src/chunk.rs",
            "engine/crates/core/euc_ecs/src/storage.rs",
        ] {
            assert!(miri_required_by(Some(file), none), "{file}");
        }
        let pin = "-const MIRI_TOOLCHAIN: &str = \"nightly-a\";\n+const MIRI_TOOLCHAIN: &str = \"nightly-b\";\n";
        assert!(miri_required_by(
            Some("engine/xtask/src/main.rs"),
            Some(pin)
        ));
        // Unrelated changes, and a kernel test outside `src/`, may skip it.
        for file in [
            "docs/game-engine/modules/core/memory.md",
            "engine/crates/core/euc_ecs/src/world.rs",
            "engine/crates/core/euc_kernel/tests/frame.rs",
        ] {
            assert!(!miri_required_by(Some(file), none), "{file}");
        }
        assert!(!miri_required_by(
            Some("engine/xtask/src/main.rs"),
            Some("+// a comment\n")
        ));
        // When git fails, it must run.
        assert!(miri_required_by(None, none));
        assert!(miri_required_by(Some("README.md"), None));
    }
}
