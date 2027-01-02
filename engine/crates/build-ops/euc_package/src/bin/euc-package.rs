//! `euc-package`: builds a game in release and packs it into a signed desktop archive with its
//! notices, or a store build. Also verifies archives and makes signing keys.
//!
//! ```text
//! euc-package package --game <crate> [--platform linux|windows|macos] [--arch x86_64|aarch64]
//!     [--store sideload|steam|first-party] --out <dir> --key <file>
//!     [--binary <file>] [--bin <name>] [--features <list>] [--content <dir>]
//!     [--runtime <dir>] [--pso <dir>] [--content-licences <file>] [--licence-texts <dir>]
//!     [--product <name>] [--version <text>] [--bundle-id <id>]
//!     [--microphone-use <text>] [--shipping]
//!     [--store-config <file>] [--upload] [--engine <dir>]
//!     [--symbols <store dir> [--debuginfo] | --no-symbols]
//! euc-package package --hosted-server --game <crate> [--platform linux|windows] ... (as above)
//! euc-package package --target linux-server[-x86_64|-arm64] --game <crate> --binary <file>
//!     --port <udp port> --out <dir> [--features <list>] [--licence-texts <dir>] [--engine <dir>]
//!     (--symbols <store dir> [--debuginfo] | --no-symbols)
//! euc-package package --target web --site <xtask web folder> --out <dir>
//!     --manifest-path <game>/Cargo.toml [--product <name>] [--content-licences <file>]
//!     [--licence-texts <dir>] [--no-wasm-opt]
//! euc-package symbolicate --symbols <store dir> --report <report.json>
//! euc-package cert check|report ... (`euc-package/cert.rs`)
//! euc-package verify <archive.zip> --trust <key.pub>... [--dev]
//! euc-package keygen --out <file> [--release]
//! euc-package content-key --key <secret key or .pub> [--project <dir>]
//! euc-package sign-content --key <file> --project <dir> <package.mpak>...
//! euc-package notices --game <crate> --out <dir> [--platform ..] [--arch ..] [--features ..]
//!     [--content <dir>] [--content-licences <file>] [--licence-texts <dir>]
//! ```
//!
//! `--content` is the content cook's output for the target (`eucalyptus-cook cook --out <dir>`
//! writes `<dir>/<target>/`): its `content.mpak` and `notices/` ship in the package's content
//! folder, its `licences.json` gives the content rows unless `--content-licences` names another
//! list, and the licence texts in `notices/` are written into `NOTICES.txt`.
//!
//! A Linux binary's symbols go to the symbol store before the packer strips it (TELE-06): the
//! build keeps its symbols (`strip = false`), `--symbols` names the store folder, and the
//! packer strips with the toolchain's `llvm-objcopy`. A shipping Linux package and every server
//! image must give `--symbols` or `--no-symbols`. `symbolicate` prints a crash report's frames
//! with names from the store.
//!
//! The signing key is a file outside the repo, given by `--key` or `EUC_PACKAGE_KEY`. Code
//! signing and store upload run only when their tools are configured in the environment; the
//! packer says what it skipped.

#[path = "euc-package/cert.rs"]
mod cert;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use euc_package::archive::{archive_stem, verify_archive, write_archive};
use euc_package::codesign::{CodeSignConfig, CodeSignOutcome};
use euc_package::notices::{
    cargo_metadata, crates_from_metadata, load_content_licences, load_content_texts, Notices,
    COOK_LICENCE_REPORT, COOK_NOTICES_DIR, NOTICES_JSON_FILE, NOTICES_TEXT_FILE,
};
use euc_package::pack::{PackRequest, Packager};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::store::{FirstPartyDepot, SteamConfig, SteamPipe, StoreUploader, UploadOutcome};
use euc_package::symbols::SymbolsPolicy;
use euc_package::{Arch, KeyKind, PcOs, PcStore, PlatformTarget, PublicKey, VerifyPolicy};

const ENV_KEY: &str = "EUC_PACKAGE_KEY";

const USAGE: &str = "\
Usage: euc-package package --game <crate> --out <dir> --key <file> [options]
       euc-package package --hosted-server --game <crate> --out <dir> --key <file>
                           [--platform linux|windows] [options]
       euc-package package --target linux-server --game <crate> --binary <file>
                           --port <udp port> --out <dir> [options]
       euc-package package --target web --site <dir> --out <dir>
                           --manifest-path <game>/Cargo.toml [options]
       euc-package verify <archive.zip> --trust <key.pub>... [--dev]
       euc-package keygen --out <file> [--release]
       euc-package content-key --key <secret key or .pub> [--project <dir>]
       euc-package sign-content --key <file> --project <dir> <package.mpak>...
       euc-package notices --game <crate> --out <dir> [options]
       euc-package cert check|report [options] (euc-package cert help)

package options:
  --platform linux|windows|macos   target OS (default: this machine's)
  --arch x86_64|aarch64            target CPU (default: this machine's)
  --store sideload|steam|first-party
                                   what to produce (default: sideload zip)
  --binary <file>                  a built binary to pack instead of building the game
  --bin <name>                     the game's binary target (default: the crate name)
  --features <a,b>                 the game crate's features for the build and the notices
  --content <dir>                  cooked content: a content cook's output for the target
                                   (content.mpak and notices/), or .mpak packages and the
                                   .mreg registry
  --runtime <dir>                  files that sit beside the binary
  --pso <dir>                      the PSO payload (pso_manifest.ron and its blobs)
  --content-licences <file>        content attribution rows (RON or JSON; default: the
                                   cook's licences.json in --content)
  --licence-texts <dir>            licence text overrides, <crate>-<version>.txt or <crate>.txt
  --product <name>                 product name (default: the crate name)
  --version <text>                 version (default: the crate version)
  --bundle-id <id>                 macOS bundle identifier
  --microphone-use <text>          why the game uses the microphone, shown by macOS
  --shipping                       a shipping package: a release key is required
  --store-config <file>            store ids for --store steam
  --upload                         hand the build to the store tool when it is configured
  --engine <dir>                   the engine workspace (default: found from here)
  --symbols <dir>                  the symbol store: publish the Linux binary's symbols there,
                                   then strip it (a shipping Linux package needs this or
                                   --no-symbols)
  --debuginfo                      with --symbols: also keep the unstripped binary in the store
                                   (the default for --shipping and server images, so crash
                                   reports get file and line; --no-debuginfo leaves it out)
  --no-symbols                     strip without publishing; crashes cannot be read

package --hosted-server (a server that players run themselves, for Windows or Linux):
  takes the options above, and makes the same signed archive from a server crate. It builds
  with the server-ship profile and refuses a build that links a client or tool crate.
  Put the store's library for servers in --runtime. The server writes its settings file at its
  first start, so the archive has none

package --target linux-server (the dedicated server's OCI image; no signing key):
  --target linux-server[-x86_64|-arm64]
                                   linux-server is this machine's CPU
  --binary <file>                  the server-ship binary (xtask build --profile server-ship)
  --port <port>                    the transport port, exposed over UDP
  --symbols <dir> | --no-symbols   as above; one of them is required
  --accepted <client package>      a signed client package (image folder or .zip) whose build
                                   the server accepts; repeat for each platform. Its
                                   integrity.ron goes to /server/integrity (PKG-13)
  --trust <key.pub>                the release key --accepted packages are verified with
  --dev                            also accept dev-key client packages
  --accepted-unsigned <file.ron>   a loose build manifest, development only; recorded in the
                                   image's labels
  package.server_base_image empty means FROM scratch: the binary must be static

package --target web (a static host's folder from `xtask web`'s; no signing key):
  --site <dir>                     the folder `xtask web` wrote
  --out <dir>                      the release folder to write; it must not exist
  --manifest-path <file>           the game's Cargo.toml, for the notices and the settings
  --content-licences <file>        content attribution rows (RON or JSON)
  --licence-texts <dir>            licence text overrides, as above
  --no-wasm-opt                    do not run binaryen's wasm-opt -Oz even when installed
  package.web_max_wasm_mb is the largest wasm the release may have
  A wasm built with a content key (xtask web --key) ships only packages signed with it

content-key (the content key a game's build carries, IO-37):
  prints the EUC_CONTENT_KEY value that builds a game trusting --key; package --game sets it
  by itself, so this is for a binary built elsewhere and passed with --binary

sign-content (signs a browser build's packages in place; package signs a desktop pack's):
  --project <dir>                  the game's repository; the key must lie outside it

symbolicate (a crash report's frames, with function names from the symbol store):
  --symbols <dir>                  the symbol store
  --report <file>                  the report.json a crash wrote

The signing key comes from --key or EUC_PACKAGE_KEY and must live outside the repo.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let parsed = match Args::parse(rest) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("error: {err}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if command == "cert" {
        return cert::run(&parsed);
    }
    let result = match command.as_str() {
        "package" => package(&parsed),
        "verify" => verify(&parsed),
        "keygen" => keygen(&parsed),
        "content-key" => content_key(&parsed),
        "sign-content" => sign_content(&parsed),
        "notices" => notices_only(&parsed),
        "symbolicate" => symbolicate(&parsed),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        other => Err(format!("unknown command {other:?}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Flags with values, repeatable flags, bare switches and positional arguments.
#[derive(Default)]
struct Args {
    values: Vec<(String, String)>,
    switches: Vec<String>,
    positional: Vec<String>,
}

const SWITCHES: &[&str] = &[
    "shipping",
    "upload",
    "dev",
    "release",
    "debuginfo",
    "no-debuginfo",
    "no-symbols",
    "no-wasm-opt",
    "hosted-server",
];

impl Args {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut out = Self::default();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            if let Some(flag) = arg.strip_prefix("--") {
                if let Some((name, value)) = flag.split_once('=') {
                    out.values.push((name.into(), value.into()));
                } else if SWITCHES.contains(&flag) {
                    out.switches.push(flag.into());
                } else {
                    let value = iter
                        .next()
                        .ok_or_else(|| format!("--{flag} needs a value"))?;
                    out.values.push((flag.into(), value.clone()));
                }
            } else {
                out.positional.push(arg.clone());
            }
        }
        Ok(out)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        self.get(name).map(PathBuf::from)
    }

    fn require(&self, name: &str) -> Result<&str, String> {
        self.get(name)
            .ok_or_else(|| format!("--{name} is required"))
    }

    fn switch(&self, name: &str) -> bool {
        self.switches.iter().any(|switch| switch == name)
    }

    fn check_known(&self, known: &[&str]) -> Result<(), String> {
        for (name, _) in &self.values {
            if !known.contains(&name.as_str()) {
                return Err(format!("unknown option --{name}"));
            }
        }
        for name in &self.switches {
            if !known.contains(&name.as_str()) {
                return Err(format!("unknown option --{name}"));
            }
        }
        Ok(())
    }
}

/// The game, target and notices inputs shared by `package` and `notices`.
struct Game {
    engine: PathBuf,
    project: PathBuf,
    name: String,
    version: String,
    has_bin: bool,
    target: PlatformTarget,
    features: Vec<String>,
}

fn game(args: &Args, store: PcStore) -> Result<Game, String> {
    let name = args.require("game")?.to_string();
    let engine = match args.path("engine") {
        Some(path) => path,
        None => find_engine()?,
    };
    let engine = engine
        .canonicalize()
        .map_err(|err| format!("{}: {err}", engine.display()))?;
    let project = engine
        .parent()
        .ok_or("the engine folder has no parent")?
        .to_path_buf();
    let os = match args.get("platform") {
        Some(text) => PcOs::parse(text).ok_or_else(|| format!("unknown platform {text:?}"))?,
        None => PcOs::host().ok_or("this machine's OS is not a packaging target")?,
    };
    let arch = match args.get("arch") {
        Some(text) => Arch::parse(text).ok_or_else(|| format!("unknown arch {text:?}"))?,
        None => Arch::host().ok_or("this machine's CPU is not a packaging target")?,
    };
    let features: Vec<String> = args
        .get("features")
        .map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|feature| !feature.is_empty())
                .map(|feature| {
                    if feature.contains('/') {
                        feature.to_string()
                    } else {
                        format!("{name}/{feature}")
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let (version, has_bin) = package_info(&engine, &name)?;
    Ok(Game {
        engine,
        project,
        name,
        version,
        has_bin,
        target: PlatformTarget::pc(os, arch, store),
        features,
    })
}

/// The game crate's version and whether it has a binary target, from `cargo metadata`.
fn package_info(engine: &Path, name: &str) -> Result<(String, bool), String> {
    let output = std::process::Command::new(cargo())
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(engine.join("Cargo.toml"))
        .output()
        .map_err(|err| format!("cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|err| format!("cargo metadata: {err}"))?;
    let package = meta["packages"]
        .as_array()
        .and_then(|packages| packages.iter().find(|package| package["name"] == name))
        .ok_or_else(|| format!("{name} is not a crate in {}", engine.display()))?;
    let version = package["version"].as_str().unwrap_or("0.0.0").to_string();
    let has_bin = package["targets"].as_array().is_some_and(|targets| {
        targets.iter().any(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
    });
    Ok((version, has_bin))
}

fn notices(args: &Args, game: &Game, product: &str) -> Result<Notices, String> {
    let metadata = cargo_metadata(&game.engine, Some(game.target.triple()), &game.features)
        .map_err(|err| err.to_string())?;
    let texts = args.path("licence-texts");
    let crates = crates_from_metadata(&metadata, &game.name, texts.as_deref())
        .map_err(|err| err.to_string())?;
    let cooked = args.path("content");
    let licences = args.path("content-licences").or_else(|| {
        let report = cooked.as_ref()?.join(COOK_LICENCE_REPORT);
        report.is_file().then_some(report)
    });
    let content = match licences {
        Some(path) => load_content_licences(&path).map_err(|err| err.to_string())?,
        None => Vec::new(),
    };
    let texts = match cooked.map(|dir| dir.join(COOK_NOTICES_DIR)) {
        Some(dir) if dir.is_dir() => load_content_texts(&dir).map_err(|err| err.to_string())?,
        _ => Vec::new(),
    };
    Ok(Notices::new(product, crates, content)
        .map_err(|err| err.to_string())?
        .with_content_texts(texts))
}

fn package(args: &Args) -> Result<(), String> {
    if let Some(target) = args.get("target") {
        if target == "web" {
            return web_release(args);
        }
        return server_image(args, target);
    }
    args.check_known(&[
        "game",
        "platform",
        "arch",
        "store",
        "out",
        "key",
        "binary",
        "bin",
        "features",
        "content",
        "runtime",
        "pso",
        "content-licences",
        "licence-texts",
        "product",
        "version",
        "bundle-id",
        "microphone-use",
        "shipping",
        "store-config",
        "upload",
        "engine",
        "symbols",
        "debuginfo",
        "no-debuginfo",
        "no-symbols",
        "hosted-server",
    ])?;
    let hosted = args.switch("hosted-server");
    if hosted {
        for client_only in ["store", "pso", "bundle-id", "microphone-use"] {
            if args.get(client_only).is_some() {
                return Err(format!("--hosted-server does not take --{client_only}"));
            }
        }
    }
    let symbols = symbols_policy(args, args.switch("shipping"))?;
    let store = match args.get("store") {
        Some(text) => PcStore::parse(text).ok_or_else(|| format!("unknown store {text:?}"))?,
        None => PcStore::Sideload,
    };
    // Store inputs are checked before anything is built or packed.
    let uploader: Option<Box<dyn StoreUploader>> = match store {
        PcStore::Sideload => None,
        PcStore::Steam => {
            let config = args
                .path("store-config")
                .ok_or("--store steam needs --store-config <file> with the app and depot ids")?;
            let config = SteamConfig::load(&config).map_err(|err| err.to_string())?;
            Some(Box::new(SteamPipe::from_env(config)))
        }
        PcStore::FirstParty => Some(Box::new(FirstPartyDepot::from_env())),
        PcStore::Epic => return Err("the Epic store adapter is not built yet".into()),
    };
    let game = game(args, store)?;
    if hosted {
        if game.target.os() == PcOs::Macos {
            return Err("--hosted-server makes packages for linux and windows".into());
        }
        let (crates, features) = euc_package::server_image::build_closure(
            &game.engine,
            &game.name,
            game.target.triple(),
            &game.features,
        )
        .map_err(|err| err.to_string())?;
        euc_package::server_image::prove_features(&crates, &features)
            .map_err(|err| err.to_string())?;
        println!("server ok: {} links no client or tool crate", game.name);
        if args.get("binary").is_some() {
            println!("server: that is of the crates; the --binary given was not looked into");
        }
        let app_id = args.path("runtime").map(|dir| dir.join("steam_appid.txt"));
        if app_id.is_some_and(|file| file.exists()) {
            return Err("steam_appid.txt is for development: take it out of --runtime".into());
        }
    }
    let out = PathBuf::from(args.require("out")?);
    let key_path = args
        .path("key")
        .or_else(|| std::env::var_os(ENV_KEY).map(PathBuf::from))
        .ok_or_else(|| format!("give a signing key with --key or {ENV_KEY}"))?;
    let key = SigningKey::load(&key_path, Some(&game.project)).map_err(|err| err.to_string())?;
    let shipping = args.switch("shipping");
    if shipping && key.kind() == KeyKind::Dev {
        return Err("a dev signing key cannot sign a shipping package".into());
    }
    let product = args.get("product").unwrap_or(&game.name).to_string();
    let version = args.get("version").unwrap_or(&game.version).to_string();
    let settings = PackageSettings::load(&game.project).map_err(|err| err.to_string())?;

    let binary = match args.path("binary") {
        Some(path) => path,
        None => build_release(args, &game, &key.public_key())?,
    };
    println!(
        "notices: reading cargo metadata for {}",
        game.target.triple()
    );
    let notices = notices(args, &game, &product)?;
    println!(
        "notices: {} crates ({} third-party), {} content rows, {} content licence texts",
        notices.crates.len(),
        notices.third_party().count(),
        notices.content.len(),
        notices.content_texts.len()
    );

    let request = PackRequest {
        product: product.clone(),
        version: version.clone(),
        target: game.target,
        profile: if hosted { "server-ship" } else { "release" }.into(),
        shipping,
        build_id: None,
        executable: binary,
        runtime_dir: args.path("runtime"),
        content_dir: args.path("content"),
        pso_dir: args.path("pso"),
        notices,
        bundle_id: args.get("bundle-id").map(str::to_string),
        microphone_use: args.get("microphone-use").map(str::to_string),
        symbols,
    };
    std::fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    let image = out.join(format!("{product}-{version}-{}.image", game.target.tag()));
    if image.exists() {
        return Err(format!(
            "{} already exists; remove it or pick another --out",
            image.display()
        ));
    }
    let packager = Packager::new(&settings).map_err(|err| err.to_string())?;
    println!(
        "pack: {} workers, {} KiB average chunks",
        settings.worker_count(),
        settings.chunk_avg_kib
    );
    let packed = packager
        .pack(&request, &image, &key, &CodeSignConfig::from_env())
        .map_err(|err| err.to_string())?;
    for outcome in &packed.codesign {
        match outcome {
            CodeSignOutcome::Signed { tool, what } => {
                println!("codesign: {tool} signed {}", what.join(", "))
            }
            CodeSignOutcome::Skipped { step, reason } => {
                println!("codesign: skipped {step}: {reason}")
            }
        }
    }
    let manifest = &packed.manifest;
    println!(
        "manifest: {} files, {} bytes, build {}, manifest hash {}, signed by {} key {}",
        manifest.files.len(),
        manifest.total_bytes(),
        manifest.build_id,
        manifest.manifest_hash,
        match key.kind() {
            KeyKind::Dev => "dev",
            KeyKind::Release => "release",
        },
        key.public_key().key_id()
    );

    if !manifest.mpaks.is_empty() {
        match &packed.content_key {
            Some(id) => println!("content signature: checked by the game with key {id}"),
            None => println!(
                "content signature: not checked (the game carries no content key: it takes one \
                 with `desc.content_key = euc_client::content_key!();`)"
            ),
        }
    }

    let trusted = [key.public_key()];
    let policy = if shipping {
        VerifyPolicy::STRICT
    } else {
        VerifyPolicy::DEV
    };
    let Some(uploader) = uploader else {
        let zip = out.join(format!("{}.zip", archive_stem(manifest)));
        let summary = write_archive(&packed.dir, manifest, &zip).map_err(|err| err.to_string())?;
        verify_archive(&zip, &trusted, policy).map_err(|err| err.to_string())?;
        for name in [NOTICES_TEXT_FILE, NOTICES_JSON_FILE] {
            if let Some(file) = manifest
                .files
                .iter()
                .find(|file| file.path.rsplit('/').next() == Some(name))
            {
                let target = out.join(name);
                std::fs::copy(packed.dir.join(&file.path), &target)
                    .map_err(|err| format!("{}: {err}", target.display()))?;
            }
        }
        println!(
            "archive: {} ({} entries, {} bytes, blake3 {}), verified",
            summary.path.display(),
            summary.entries,
            summary.bytes,
            summary.hash
        );
        println!(
            "notices: {} and {}",
            out.join(NOTICES_TEXT_FILE).display(),
            out.join(NOTICES_JSON_FILE).display()
        );
        if args.switch("upload") {
            println!("upload: a sideload archive has no store");
        }
        return Ok(());
    };
    let build = uploader
        .prepare(&packed, &out)
        .map_err(|err| err.to_string())?;
    println!(
        "store: {} build at {}, description {}",
        store.as_str(),
        build.root.display(),
        build.description.display()
    );
    if args.switch("upload") {
        match uploader.upload(&build).map_err(|err| err.to_string())? {
            UploadOutcome::Uploaded { tool } => {
                println!("upload: handed to {tool}; set the build live in the store's tools")
            }
            UploadOutcome::Skipped { reason } => println!("upload: skipped: {reason}"),
        }
    } else {
        println!("upload: not asked for; pass --upload to hand the build to the store tool");
    }
    Ok(())
}

/// The client builds a server image accepts (PKG-13): each `--accepted` client package (an
/// image folder or its `.zip`) verified against the `--trust` keys and checked against its own
/// `integrity.ron`, and, for development only, each `--accepted-unsigned` loose manifest.
/// The manifests, whether any was unsigned, and whether any package was dev-signed.
type Accepted = (Vec<euc_anticheat::integrity::BuildManifest>, bool, bool);

fn accepted_clients(args: &Args) -> Result<Accepted, String> {
    use euc_package::integrity::{accepted_from_package, accepted_unsigned};
    let packages = args.all("accepted");
    let loose = args.all("accepted-unsigned");
    let trusted = args
        .all("trust")
        .into_iter()
        .map(|path| PublicKey::load(Path::new(path)).map_err(|err| format!("{path}: {err}")))
        .collect::<Result<Vec<_>, _>>()?;
    if !packages.is_empty() && trusted.is_empty() {
        return Err("--accepted needs the release key: give --trust <key.pub>".into());
    }
    let policy = if args.switch("dev") {
        VerifyPolicy::DEV
    } else {
        VerifyPolicy::STRICT
    };
    let mut out = Vec::new();
    let mut dev = false;
    for package in packages {
        let client = accepted_from_package(Path::new(package), &trusted, policy)
            .map_err(|err| format!("--accepted {package}: {err}"))?;
        println!(
            "accepted: {package}, build {}{}",
            client.manifest.manifest_digest(),
            if client.dev_key {
                " (DEV-signed; the image's labels say so)"
            } else {
                ""
            }
        );
        dev |= client.dev_key;
        out.push(client.manifest);
    }
    for file in &loose {
        let manifest = accepted_unsigned(Path::new(file))
            .map_err(|err| format!("--accepted-unsigned {file}: {err}"))?;
        println!(
            "accepted UNSIGNED: {file}, build {} (development only; the image's labels say so)",
            manifest.manifest_digest()
        );
        out.push(manifest);
    }
    Ok((out, !loose.is_empty(), dev))
}

/// `package --target linux-server`: the dedicated server's OCI image layout from a
/// `server-ship` binary (PKG-03).
fn server_image(args: &Args, target: &str) -> Result<(), String> {
    use euc_package::server_image::{
        build_closure, build_server_image, BaseImage, ServerImageInput,
    };
    use euc_package::symbols::{prepare_executable, publish_release, ReleaseBinary};
    use euc_package::BuildId;
    args.check_known(&[
        "target",
        "game",
        "binary",
        "features",
        "port",
        "out",
        "content-licences",
        "licence-texts",
        "product",
        "engine",
        "symbols",
        "debuginfo",
        "no-debuginfo",
        "no-symbols",
        "accepted",
        "accepted-unsigned",
        "trust",
        "dev",
    ])?;
    // A server image is a shipped build (server-ship), so it keeps its debuginfo by default.
    let symbols = symbols_policy(args, true)?;
    let (accepted, accepted_unsigned, accepted_dev) = accepted_clients(args)?;
    let target = PlatformTarget::parse_server(target).ok_or_else(|| {
        format!(
            "unknown target {target:?}: linux-server, linux-server-x86_64 or linux-server-arm64"
        )
    })?;
    let mut game = game(args, PcStore::Sideload)?;
    game.target = target;
    let out = PathBuf::from(args.require("out")?);
    let binary_path = args.path("binary").ok_or(
        "--binary is required: build it with `cargo run -p xtask -- build --profile server-ship -p <game>`",
    )?;
    let port: u16 = args
        .require("port")?
        .parse()
        .map_err(|_| "--port must be a UDP port number".to_string())?;
    let settings = PackageSettings::load(&game.project).map_err(|err| err.to_string())?;
    let base = BaseImage::parse(&settings.server_base_image).map_err(|err| err.to_string())?;
    let product = args.get("product").unwrap_or(&game.name).to_string();
    println!(
        "closure: cargo tree for {} on {}",
        game.name,
        target.triple()
    );
    let (crates, features) =
        build_closure(&game.engine, &game.name, target.triple(), &game.features)
            .map_err(|err| err.to_string())?;
    let notices = notices(args, &game, &product)?;
    let binary =
        std::fs::read(&binary_path).map_err(|err| format!("{}: {err}", binary_path.display()))?;
    let binary_name = binary_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the binary has no file name")?
        .to_string();
    // A server image always ships: its symbols are published and it is stripped, or the
    // command says `--no-symbols` (TELE-06).
    let prepared = prepare_executable(
        &binary,
        true,
        true,
        &symbols,
        &euc_package::machine_paths::MachinePaths::of_this_machine(Some(&binary_path)),
    )
    .map_err(|err| err.to_string())?;
    let binary = prepared.bytes;
    let build_id = BuildId::from_digest(euc_package::Digest::of(&binary));
    match (&prepared.id, &symbols) {
        (Some(id), SymbolsPolicy::Publish { store, .. }) => {
            publish_release(
                store,
                build_id,
                vec![ReleaseBinary {
                    name: binary_name.clone(),
                    id: id.clone(),
                }],
            )
            .map_err(|err| err.to_string())?;
            println!("symbols: published under build id {id}; the binary is stripped");
        }
        _ => println!("symbols: not published (--no-symbols); the binary is stripped"),
    }
    let layout = build_server_image(&ServerImageInput {
        binary_name: &binary_name,
        binary: &binary,
        notices: &notices.to_text(),
        build_id,
        arch: target.arch(),
        health_port: port,
        crates: &crates,
        features: &features,
        base,
        accepted: &accepted,
        accepted_unsigned,
        accepted_dev,
    })
    .map_err(|err| err.to_string())?;
    let dir = out.join(format!("{product}-{}.oci", target.tag()));
    if dir.exists() {
        return Err(format!(
            "{} already exists; remove it or pick another --out",
            dir.display()
        ));
    }
    layout.write(&dir).map_err(|err| err.to_string())?;
    let image = &layout.image;
    println!(
        "server image: {} ({} workspace crates, editor and tools off), {} blake3 {}, user {}, \
         entrypoint {}, port {port}/udp{}",
        dir.display(),
        crates.len(),
        image.oci_digest,
        image.digest,
        image.user,
        image.entrypoint.join(" "),
        match &image.base {
            Some(base) => format!(", needs assembly onto {}", base.name),
            None => ", from scratch".into(),
        }
    );
    Ok(())
}

/// `package --target web`: the release form of the folder `xtask web` wrote, for a static host
/// (PKG-24). The game may live in its own repository: `--manifest-path` names it, its notices
/// come from its browser build's dependencies, and the settings from its workspace.
fn web_release(args: &Args) -> Result<(), String> {
    use euc_package::web::{pack_web, WasmOpt, WebPackRequest};
    args.check_known(&[
        "target",
        "site",
        "out",
        "manifest-path",
        "product",
        "content-licences",
        "licence-texts",
        "no-wasm-opt",
        "engine",
    ])?;
    let site = PathBuf::from(args.require("site")?);
    let out = PathBuf::from(args.require("out")?);
    let manifest = PathBuf::from(args.require("manifest-path")?);
    let manifest = manifest
        .canonicalize()
        .map_err(|err| format!("--manifest-path {}: {err}", manifest.display()))?;
    let dir = manifest
        .parent()
        .filter(|_| {
            manifest
                .file_name()
                .is_some_and(|name| name == "Cargo.toml")
        })
        .ok_or("--manifest-path names the game's Cargo.toml")?;
    println!("notices: reading cargo metadata for {WEB_TARGET}");
    let metadata = cargo_metadata(dir, Some(WEB_TARGET), &[]).map_err(|err| err.to_string())?;
    let (name, workspace) = web_game(&metadata, &manifest)?;
    let product = args.get("product").unwrap_or(&name).to_string();
    let texts = args.path("licence-texts");
    let crates =
        crates_from_metadata(&metadata, &name, texts.as_deref()).map_err(|err| err.to_string())?;
    let content = match args.path("content-licences") {
        Some(path) => load_content_licences(&path).map_err(|err| err.to_string())?,
        None => Vec::new(),
    };
    let notices = Notices::new(&product, crates, content).map_err(|err| err.to_string())?;
    println!(
        "notices: {} crates ({} third-party), {} content rows",
        notices.crates.len(),
        notices.third_party().count(),
        notices.content.len()
    );
    // The project is the game's repository: the nearest folder above its workspace with `.git`.
    let project = workspace
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(&workspace);
    let settings = PackageSettings::load(project).map_err(|err| err.to_string())?;
    let request = WebPackRequest {
        site,
        max_wasm_mb: settings.web_max_wasm_mb,
        wasm_opt: if args.switch("no-wasm-opt") {
            WasmOpt::Skip
        } else {
            WasmOpt::Auto
        },
        notices,
    };
    let release = pack_web(&request, &out).map_err(|err| err.to_string())?;
    print!("{}", release.report());
    Ok(())
}

/// The browser's target triple.
const WEB_TARGET: &str = "wasm32-unknown-unknown";

/// The package at `manifest` and its workspace root, from `cargo metadata`.
fn web_game(metadata: &str, manifest: &Path) -> Result<(String, PathBuf), String> {
    let meta: serde_json::Value =
        serde_json::from_str(metadata).map_err(|err| format!("cargo metadata: {err}"))?;
    let name = meta["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|package| {
            package["manifest_path"]
                .as_str()
                .and_then(|path| Path::new(path).canonicalize().ok())
                .is_some_and(|path| path == manifest)
        })
        .and_then(|package| package["name"].as_str())
        .ok_or_else(|| format!("{} is not a package manifest", manifest.display()))?;
    let workspace = meta["workspace_root"]
        .as_str()
        .map(PathBuf::from)
        .ok_or("cargo metadata gave no workspace root")?;
    Ok((name.to_string(), workspace))
}

/// `--symbols <dir>`, `--no-symbols` or neither. A `shipping` pack keeps the unstripped file
/// in the store unless `--no-debuginfo` (PKG-30); another only with `--debuginfo`.
fn symbols_policy(args: &Args, shipping: bool) -> Result<SymbolsPolicy, String> {
    let (on, off) = (args.switch("debuginfo"), args.switch("no-debuginfo"));
    if on && off {
        return Err("give --debuginfo or --no-debuginfo, not both".into());
    }
    match (args.path("symbols"), args.switch("no-symbols")) {
        (Some(_), true) => Err("give --symbols or --no-symbols, not both".into()),
        (Some(store), false) => Ok(SymbolsPolicy::publish(store, shipping, on, off)),
        (None, _) if on || off => Err("--debuginfo and --no-debuginfo need --symbols".into()),
        (None, true) => Ok(SymbolsPolicy::Declined),
        (None, false) => Ok(SymbolsPolicy::Unset),
    }
}

/// `symbolicate`: a crash report's frames, innermost first, with names from the store.
fn symbolicate(args: &Args) -> Result<(), String> {
    args.check_known(&["symbols", "report"])?;
    let store = PathBuf::from(args.require("symbols")?);
    let path = PathBuf::from(args.require("report")?);
    let report = euc_diagnostics::CrashReport::read(&path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    let (frames, named) =
        euc_package::symbols::symbolicate_report(&store, &report).map_err(|err| err.to_string())?;
    println!(
        "{:?} on thread {}: {}",
        report.kind, report.thread, report.message
    );
    if report.modules.is_empty() {
        println!("the report names no module, so its frames cannot be looked up");
    }
    for module in &report.modules {
        println!("module {} {}", module.name, module.id);
    }
    for (i, frame) in frames.iter().enumerate() {
        println!("{i:>3}  {frame}");
    }
    println!("{named} of {} frames named", frames.len());
    Ok(())
}

/// Builds the game's binary in release for the target and returns its path. It carries `key` as
/// its content key when `--content` holds a package, which the pack signs with it (IO-37).
fn build_release(args: &Args, game: &Game, key: &PublicKey) -> Result<PathBuf, String> {
    check_ship_features(game)?;
    if !game.has_bin {
        return Err(format!(
            "{} has no binary target to build; pass a built binary with --binary",
            game.name
        ));
    }
    let host = PlatformTarget::host(PcStore::Sideload).ok_or("unknown host")?;
    let cross = host.triple() != game.target.triple();
    let bin = args.get("bin").unwrap_or(&game.name).to_string();
    // The shipping profile through build-system's plan (PKG-30): line tables, the folder
    // remap the pack's path check wants, and the profile's codegen options.
    use euc_package::release_build::{release_build_plan, RELEASE_PROFILE, SERVER_PROFILE};
    let profile = if args.switch("hosted-server") {
        SERVER_PROFILE
    } else {
        RELEASE_PROFILE
    };
    let profile = euc_build::BuildProfile::get_or_engine(&game.engine, profile)?;
    let plan = release_build_plan(
        &profile,
        &game.name,
        &bin,
        cross.then(|| game.target.triple()),
        &game.features,
        &euc_build::BuildSettings::load(&game.engine.join("..")),
        &euc_build::BuildHost::detect(&game.engine),
    );
    println!(
        "build: cargo {} (profile {})",
        plan.args.join(" "),
        profile.name
    );
    let content_key =
        euc_package::content_key::pack_content_key(args.path("content").as_deref(), key)
            .map_err(|err| err.to_string())?;
    let mut build = std::process::Command::new(cargo());
    build
        .current_dir(&game.engine)
        .args(&plan.args)
        .envs(plan.env.iter().map(|(k, v)| (k, v)));
    euc_package::content_key::set_content_key(&mut build, content_key.as_deref());
    let status = build
        .status()
        .map_err(|err| format!("cargo build: {err}"))?;
    if !status.success() {
        return Err(format!("cargo build failed with {status}"));
    }
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| game.engine.join("target"));
    let mut dir = target_dir;
    if cross {
        dir.push(game.target.triple());
    }
    dir.push("release");
    let path = dir.join(format!("{bin}{}", game.target.exe_suffix()));
    if !path.is_file() {
        return Err(format!("the build left no binary at {}", path.display()));
    }
    Ok(path)
}

/// The shipping feature rule on the build [`build_release`] is about to make (PKG-29): no dev-only
/// or test-only feature of an engine or workspace crate, however it is turned on, so
/// `euc-package package` run directly is checked as `xtask package` is. The game's own
/// `Cargo.lock` is read and never rewritten when there is one.
fn check_ship_features(game: &Game) -> Result<(), String> {
    let manifest = game.engine.join("Cargo.toml");
    let packages = [game.name.clone()];
    let tree = euc_build::ShipTree {
        manifest: Some(&manifest),
        packages: &packages,
        target: Some(game.target.triple()),
        features: &game.features,
        no_default_features: false,
        locked: game.engine.join("Cargo.lock").is_file(),
    };
    euc_build::check_shipped_features(&tree, |args| {
        let out = std::process::Command::new(cargo())
            .current_dir(&game.engine)
            .args(&args)
            .output()
            .map_err(|err| format!("could not run cargo tree: {err}"))?;
        if !out.status.success() {
            return Err(format!(
                "cargo {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        String::from_utf8(out.stdout).map_err(|err| format!("cargo tree: {err}"))
    })?;
    println!(
        "ship features ok: {} turns on no dev-only or test-only engine or workspace feature",
        game.name
    );
    Ok(())
}

fn notices_only(args: &Args) -> Result<(), String> {
    args.check_known(&[
        "game",
        "platform",
        "arch",
        "features",
        "out",
        "content",
        "content-licences",
        "licence-texts",
        "product",
        "engine",
    ])?;
    let game = game(args, PcStore::Sideload)?;
    let out = PathBuf::from(args.require("out")?);
    let product = args.get("product").unwrap_or(&game.name).to_string();
    let notices = notices(args, &game, &product)?;
    std::fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    let json = notices.to_json().map_err(|err| err.to_string())?;
    for (name, text) in [
        (NOTICES_TEXT_FILE, notices.to_text()),
        (NOTICES_JSON_FILE, json),
    ] {
        let path = out.join(name);
        std::fs::write(&path, text).map_err(|err| format!("{}: {err}", path.display()))?;
        println!("wrote {}", path.display());
    }
    Ok(())
}

fn verify(args: &Args) -> Result<(), String> {
    args.check_known(&["trust", "dev"])?;
    let [archive] = args.positional.as_slice() else {
        return Err("verify takes one archive".into());
    };
    let trusted = args
        .all("trust")
        .into_iter()
        .map(|path| PublicKey::load(Path::new(path)).map_err(|err| format!("{path}: {err}")))
        .collect::<Result<Vec<_>, _>>()?;
    if trusted.is_empty() {
        return Err("give at least one --trust <key.pub>".into());
    }
    let policy = if args.switch("dev") {
        VerifyPolicy::DEV
    } else {
        VerifyPolicy::STRICT
    };
    let verified =
        verify_archive(Path::new(archive), &trusted, policy).map_err(|err| err.to_string())?;
    println!(
        "ok: {} {} {}, {} files, build {}, signed by key {}",
        verified.manifest.product,
        verified.manifest.version,
        verified.manifest.target.tag(),
        verified.manifest.files.len(),
        verified.manifest.build_id,
        verified.key.key_id()
    );
    Ok(())
}

fn keygen(args: &Args) -> Result<(), String> {
    args.check_known(&["out", "release", "engine"])?;
    let out = PathBuf::from(args.require("out")?);
    let kind = if args.switch("release") {
        KeyKind::Release
    } else {
        KeyKind::Dev
    };
    let project = match args.path("engine") {
        Some(engine) => engine
            .canonicalize()
            .map_err(|err| format!("--engine {}: {err}", engine.display()))?
            .parent()
            .map(Path::to_path_buf),
        None => project_here(),
    };
    let key = SigningKey::generate(kind).map_err(|err| err.to_string())?;
    key.save(&out, project.as_deref())
        .map_err(|err| err.to_string())?;
    println!(
        "wrote {} and its public half {}.pub (key {})",
        out.display(),
        out.display(),
        key.public_key().key_id()
    );
    Ok(())
}

/// `content-key`: the `EUC_CONTENT_KEY` value for a key file (IO-37). Never a secret.
fn content_key(args: &Args) -> Result<(), String> {
    args.check_known(&["key", "project"])?;
    let project = args.path("project").or_else(project_here);
    let key = PathBuf::from(args.require("key")?);
    let value = euc_package::content_key::value_of_key_file(&key, project.as_deref())
        .map_err(|err| err.to_string())?;
    println!("{value}");
    Ok(())
}

/// `sign-content`: signs packages in place, for a browser build's site (IO-37).
fn sign_content(args: &Args) -> Result<(), String> {
    args.check_known(&["key", "project"])?;
    if args.positional.is_empty() {
        return Err("sign-content takes the packages to sign".into());
    }
    let key = PathBuf::from(args.require("key")?);
    let project = PathBuf::from(args.require("project")?);
    let packages: Vec<PathBuf> = args.positional.iter().map(PathBuf::from).collect();
    let id = euc_package::content_key::sign_content(&key, &project, &packages)
        .map_err(|err| err.to_string())?;
    for package in &packages {
        println!("signed {} with key {id}", package.display());
    }
    Ok(())
}

/// The project a secret key must lie outside, when the command line names none: the repository of
/// the engine above here, or, in a game's own repository, which has no engine in it, the nearest
/// folder with `.git`.
fn project_here() -> Option<PathBuf> {
    if let Ok(engine) = find_engine() {
        return engine.canonicalize().ok()?.parent().map(Path::to_path_buf);
    }
    let here = std::env::current_dir().ok()?;
    let mut above = here.ancestors();
    above
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The engine workspace: the nearest folder above here with `Cargo.toml` and `xtask/`.
fn find_engine() -> Result<PathBuf, String> {
    let start = std::env::current_dir().map_err(|err| err.to_string())?;
    for dir in start.ancestors() {
        if dir.join("Cargo.toml").is_file() && dir.join("xtask").is_dir() {
            return Ok(dir.to_path_buf());
        }
        let nested = dir.join("engine");
        if nested.join("Cargo.toml").is_file() && nested.join("xtask").is_dir() {
            return Ok(nested);
        }
    }
    Err("no engine workspace above this folder; pass --engine".into())
}

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}
