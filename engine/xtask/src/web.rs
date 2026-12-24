//! `xtask web` (BUILD-30): a game crate built into a folder a browser plays. The game is built for
//! `wasm32-unknown-unknown` in release, bound by `wasm-bindgen --target web` at the version the
//! game's `Cargo.lock` pins, and written beside an `index.html` holding the page's canvas. The
//! folder works on any static host; `--serve` serves it on loopback for a person to open in
//! Chrome. The plan is `docs/game-engine/web-play.md`.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub const USAGE: &str = "cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <dir> [--bin <name>] [--content <content.mpak>] [--content-etc2 <content.mpak>] [--key <signing key file>] [--package <release dir>] [--gateway <https url> [--gateway-cert-hash <sha-256 hex>]...] [--target-dir <dir>] [--no-default-features] [--features <list>] [--serve [port] [--listen <address>]] [--smoke [shot.png] | --smoke --no-browser] [--page <game page.html>]\n       cargo run -p xtask -- web --smoke [shot.png | --no-browser] [--package] [--page <page.html>]   (the engine's 2D fixture)";

/// The port `--serve` listens on when none is given.
pub const DEFAULT_PORT: u16 = 8000;

/// The browser target every web build uses.
pub(crate) const TARGET: &str = "wasm32-unknown-unknown";

/// What `xtask web` was asked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub manifest_path: PathBuf,
    pub out: PathBuf,
    pub bin: Option<String>,
    pub content: Option<PathBuf>,
    /// The `web-client-etc2` cook's package, shipped beside `content` for adapters without BC
    /// (APIPE-50b); the page picks one by the adapter's features.
    pub content_etc2: Option<PathBuf>,
    /// `--key`: the signing key file (`euc-package keygen`) whose public half the game carries as
    /// its content key and whose secret half signs the packages in the folder (IO-37). Only
    /// `euc-package` reads it.
    pub key: Option<PathBuf>,
    /// The loopback port to serve the folder on once it is built.
    pub serve: Option<u16>,
    /// `--listen`: the address `--serve` listens on, beyond loopback, for a phone on the same
    /// network (VER-60). Unset, it listens on loopback only.
    pub listen: Option<IpAddr>,
    /// Where `--smoke` saves its screenshot: the build is played in headless Chromium (VER-31).
    pub smoke: Option<PathBuf>,
    /// `--smoke --no-browser` (VER-55): the build is checked without playing it, by
    /// [`crate::web_static::check_site`]: the wasm's imports against what the JS provides, and the
    /// exports the JS calls against the wasm's.
    pub no_browser: bool,
    /// The game is the engine's own fixture, whose marker the smoke also checks.
    pub fixture: bool,
    /// Variables every cargo command of the build runs with (starter-check's target folder and
    /// no-prompt variables, MCP-34).
    pub cargo_env: Vec<(String, OsString)>,
    /// Where `euc-package package --target web` writes the build's web release (PKG-24), which
    /// `--serve` and `--smoke` then play. Empty until [`Args::resolve`] for the fixture.
    pub package: Option<PathBuf>,
    /// The WebTransport gateway the page names (`<meta name="euc-gateway">`, KERN-45).
    pub gateway: Option<String>,
    /// SHA-256s (hex) of a development gateway's certificates
    /// (`<meta name="euc-gateway-cert-hashes">`). A client honours them only with
    /// `debug_assertions`, so a build that writes them is built with them on; a web release
    /// (`--package`) refuses them.
    pub gateway_cert_hashes: Vec<String>,
    /// Builds with `debug_assertions` on (still optimised), as certificate hashes need:
    /// `xtask web-net` writes its gateway metas after the build (KERN-45).
    pub debug_assertions: bool,
    /// Cargo features of the game's package to build with (`xtask soak net --web-fault` turns on
    /// the soak page's `test-faults`, VER-34).
    pub features: Vec<String>,
    /// `--no-default-features`: the game's package built without its default features (the touch
    /// page's canvas-only build, VER-60).
    pub no_default_features: bool,
    /// `--target-dir`: where cargo builds the game's wasm, over `CARGO_TARGET_DIR` and the
    /// default under the engine's target folder ([`build_target`], VER-58).
    pub target_dir: Option<PathBuf>,
    /// `--page`: a game's own HTML page, checked against the build's module and wasm by
    /// [`crate::web_static::check_page`] (VER-57).
    pub page: Option<PathBuf>,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Args::default();
        let mut manifest = None;
        let mut dir = None;
        let mut args = args.into_iter().peekable();
        let value = |args: &mut std::iter::Peekable<std::vec::IntoIter<String>>, flag: &str| {
            args.next()
                .ok_or_else(|| format!("{flag} needs a value; usage: {USAGE}"))
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--manifest-path" => manifest = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--out" => dir = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--bin" => out.bin = Some(value(&mut args, &arg)?),
                "--content" => out.content = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--content-etc2" => {
                    out.content_etc2 = Some(PathBuf::from(value(&mut args, &arg)?));
                }
                "--key" => out.key = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--serve" => {
                    let port = match args.peek() {
                        Some(next) if !next.starts_with('-') => {
                            let next = args.next().unwrap_or_default();
                            next.parse()
                                .map_err(|_| format!("--serve takes a port, not {next}"))?
                        }
                        _ => DEFAULT_PORT,
                    };
                    out.serve = Some(port);
                }
                "--smoke" => {
                    let shot = match args.peek() {
                        Some(next) if !next.starts_with('-') => args.next().map(PathBuf::from),
                        _ => None,
                    };
                    out.smoke = Some(shot.unwrap_or_default());
                }
                "--no-browser" => out.no_browser = true,
                "--package" => {
                    let dir = match args.peek() {
                        Some(next) if !next.starts_with('-') => args.next().map(PathBuf::from),
                        _ => None,
                    };
                    out.package = Some(dir.unwrap_or_default());
                }
                "--target-dir" => out.target_dir = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--page" => out.page = Some(PathBuf::from(value(&mut args, &arg)?)),
                "--no-default-features" => out.no_default_features = true,
                "--features" => out.features.extend(
                    value(&mut args, &arg)?
                        .split([',', ' '])
                        .filter(|f| !f.is_empty())
                        .map(str::to_string),
                ),
                "--listen" => {
                    let text = value(&mut args, &arg)?;
                    out.listen = Some(text.parse().map_err(|_| {
                        format!("--listen takes an IP address (such as 0.0.0.0), not {text}")
                    })?);
                }
                "--gateway" => out.gateway = Some(value(&mut args, &arg)?),
                "--gateway-cert-hash" => out.gateway_cert_hashes.push(value(&mut args, &arg)?),
                other => return Err(format!("unknown argument {other}; usage: {USAGE}")),
            }
        }
        check_gateway(&out)?;
        if out.listen.is_some() && out.serve.is_none() {
            return Err(format!("--listen is a mode of --serve; usage: {USAGE}"));
        }
        if out.no_browser {
            match &out.smoke {
                None => {
                    return Err(format!(
                        "--no-browser is a mode of --smoke: `web --smoke --no-browser`; usage: {USAGE}"
                    ));
                }
                Some(shot) if !shot.as_os_str().is_empty() => {
                    return Err(format!(
                        "--smoke --no-browser takes no screenshot path: nothing is played; usage: {USAGE}"
                    ));
                }
                Some(_) => {}
            }
        }
        if out.smoke.is_some() && manifest.is_none() && dir.is_none() {
            if out.key.is_some() {
                return Err(format!(
                    "--key is for a game: the fixture is signed with a key of its own; usage: {USAGE}"
                ));
            }
            out.fixture = true;
            return Ok(out);
        }
        if out.key.is_some() && out.content.is_none() {
            return Err(format!(
                "--key signs the game's content package: name it with --content; usage: {USAGE}"
            ));
        }
        out.manifest_path =
            manifest.ok_or_else(|| format!("name the game's manifest; usage: {USAGE}"))?;
        out.out = dir.ok_or_else(|| format!("name the output folder; usage: {USAGE}"))?;
        if out
            .package
            .as_ref()
            .is_some_and(|dir| dir.as_os_str().is_empty())
        {
            return Err(format!(
                "--package names the release folder; usage: {USAGE}"
            ));
        }
        Ok(out)
    }

    /// Fills in the fixture's manifest, the output folder and the screenshot's path under the
    /// engine's target folder, for what the command line left out.
    pub fn resolve(&mut self, engine: &Path, target: &Path) {
        let smoke = target.join("web-smoke");
        if self.fixture {
            self.manifest_path = engine.join(FIXTURE);
            self.out = smoke.join("site");
            // `run` writes the fixture's package here (IO-16).
            self.content.get_or_insert_with(|| smoke.join(PACKAGE));
            if let Some(dir) = &mut self.package
                && dir.as_os_str().is_empty()
            {
                *dir = smoke.join("release");
            }
        }
        if let Some(shot) = &mut self.smoke
            && shot.as_os_str().is_empty()
        {
            *shot = smoke.join("shot.png");
        }
    }
}

/// `--gateway` and `--gateway-cert-hash` (KERN-45): an `https` URL, hashes of 64 hex digits only
/// beside a gateway, and none in a web release, which relies on the web PKI (#1013 review N1).
fn check_gateway(args: &Args) -> Result<(), String> {
    if let Some(url) = &args.gateway {
        let https = url
            .get(..8)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"));
        if !https || url.len() <= 8 || url.contains(['"', '<', '>', ' ']) {
            return Err(format!("--gateway takes an https URL, not {url:?}"));
        }
    }
    if args.gateway_cert_hashes.is_empty() {
        return Ok(());
    }
    if args.gateway.is_none() {
        return Err("--gateway-cert-hash needs --gateway".into());
    }
    if args.package.is_some() {
        return Err("--gateway-cert-hash is for a development gateway: a web release (--package) relies on the web PKI".into());
    }
    for hash in &args.gateway_cert_hashes {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "--gateway-cert-hash takes a SHA-256 as 64 hex digits, not {hash:?}"
            ));
        }
    }
    Ok(())
}

/// The engine's 2D fixture game, which `web --smoke` plays when no game is named.
pub const FIXTURE: &str = "xtask/fixtures/web_2d/Cargo.toml";
/// The fixture's approved screenshot, from the engine folder: in the repository's protected
/// `goldens/` (qa-lead; VER-36). The smoke compares with it by FLIP, and fails without it.
pub const FIXTURE_GOLDEN: &str = "../goldens/web/web_2d.png";
/// The content package's name beside the page, which a browser client fetches (IO-16).
const PACKAGE: &str = "content.mpak";
/// Where `--content-etc2` puts the ETC2 package (`euc_package::web::CONTENT_ETC2_FILE`).
const PACKAGE_ETC2: &str = "content-etc2.mpak";
/// The fixture's texture in its package: one row of 16-pixel colour cells.
const FIXTURE_CELLS: &str = "fixture/cells.png";
/// The fixture's cells, left to right: the four quadrants, then the marker before and after the
/// key, red and green, which [`check_shot`] tells apart.
const FIXTURE_COLOURS: [[u8; 4]; 6] = [
    [32, 64, 160, 255],
    [224, 200, 64, 255],
    [48, 160, 96, 255],
    [200, 72, 160, 255],
    [255, 0, 0, 255],
    [0, 255, 0, 255],
];
const FIXTURE_CELL: u32 = 16;

/// The fixture's content package (IO-16): its colour cells as one cooked RGBA8 texture, its
/// blocks compressed, so the browser smoke passes only when the client fetched the package,
/// mounted it from memory and decoded it. Generated here, so no content is checked in.
pub fn fixture_package() -> Result<Vec<u8>, String> {
    fixture_package_with(false, false)
}

/// Incompressible bytes in the fixture's package in range chunks, in chunks of their own, which
/// its start set leaves out (IO-17).
const FIXTURE_FILLER: &str = "fixture/filler.bin";
const FIXTURE_FILLER_LEN: usize = 256 * 1024;

/// The fixture's package as the `web-client` cook writes one (IO-17): in 64 KiB range chunks,
/// with filler the game never reads and the dependency index its start set comes from. With
/// `start`, as a cook with `cook.start_content` naming the cells writes it (IO-20): the cells
/// first and the index naming them as its start set.
pub fn fixture_ranged_package(start: bool) -> Result<Vec<u8>, String> {
    fixture_package_with(true, start)
}

fn fixture_package_with(ranged: bool, start: bool) -> Result<Vec<u8>, String> {
    let width = FIXTURE_CELL * FIXTURE_COLOURS.len() as u32;
    let rgba: Vec<u8> = (0..FIXTURE_CELL)
        .flat_map(|_| (0..width).flat_map(|x| FIXTURE_COLOURS[(x / FIXTURE_CELL) as usize]))
        .collect();
    let texture = euc_asset_format::CookedTexture {
        name: "cells".into(),
        format: euc_asset_format::TextureFormat::Rgba8,
        usage: euc_asset_format::TextureUsage::Linear,
        width,
        height: FIXTURE_CELL,
        mips: vec![rgba],
    };
    let mut writer = euc_io::PackageWriter::new(if ranged { 0x1017 } else { 0x1016 }, 0);
    let error = |err: euc_io::IoError| format!("the fixture's package: {err}");
    writer.set_zstd_level(9).map_err(error)?;
    // With leaves, as every release cook writes it, so the page pins it (IO-24).
    writer.set_block_leaves(true);
    let cells = euc_asset_db::AssetId::from_path(FIXTURE_CELLS);
    writer
        .add(euc_io::PackageAsset {
            id: cells,
            type_name: euc_asset_db::types::TEXTURE.into(),
            path: Some(FIXTURE_CELLS.into()),
            locality: 0,
            levels: vec![texture.encode()],
        })
        .map_err(error)?;
    if ranged {
        use euc_io::ranged::{DependencyIndex, DEPENDENCY_INDEX, DEPENDENCY_INDEX_TYPE};
        writer
            .set_range_chunk(euc_io::package::MIN_RANGE_CHUNK)
            .map_err(error)?;
        let filler = euc_asset_db::AssetId::from_path(FIXTURE_FILLER);
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let bytes = (0..FIXTURE_FILLER_LEN)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect();
        writer
            .add(euc_io::PackageAsset {
                id: filler,
                type_name: euc_asset_db::types::FILE.into(),
                path: Some(FIXTURE_FILLER.into()),
                locality: u64::from(start),
                levels: vec![bytes],
            })
            .map_err(error)?;
        let mut index = DependencyIndex::default();
        index.assets.insert(FIXTURE_CELLS.into(), vec![cells]);
        index.assets.insert(FIXTURE_FILLER.into(), vec![filler]);
        if start {
            index.start = vec![cells];
        }
        writer
            .add(euc_io::PackageAsset {
                id: euc_asset_db::AssetId::from_path(DEPENDENCY_INDEX),
                type_name: DEPENDENCY_INDEX_TYPE.into(),
                path: Some(DEPENDENCY_INDEX.into()),
                locality: 0,
                levels: vec![index.encode()],
            })
            .map_err(error)?;
    }
    writer.finish().map_err(error)
}

/// The build variable a game's content key comes in, and what its value starts with (IO-37):
/// `euc_package::CONTENT_KEY_ENV` and `CONTENT_KEY_PREFIX`, the same literals.
const CONTENT_KEY_ENV: &str = "EUC_CONTENT_KEY";
const CONTENT_KEY_PREFIX: &str = "euc-content-key:";
/// `euc_package::web::CONTENT_SIGNATURE`, the same literal: the release report's line.
const CONTENT_SIGNATURE: &str = "content signature: ";

/// An ed25519 key the smoke signs its fixture's packages with (IO-37): made at run time from a
/// label, so no key is checked in and the fixture's build does not change from run to run. It
/// protects nothing.
struct FixtureKey(ed25519_dalek::SigningKey);

impl FixtureKey {
    fn new(label: &str) -> Self {
        let seed = blake3::hash(label.as_bytes());
        Self(ed25519_dalek::SigningKey::from_bytes(seed.as_bytes()))
    }

    /// The key the fixture is built with.
    fn trusted() -> Self {
        Self::new("euc web smoke fixture")
    }

    /// The [`CONTENT_KEY_ENV`] value that builds a game trusting this key.
    fn value(&self) -> String {
        let digits: String = self
            .0
            .verifying_key()
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("{CONTENT_KEY_PREFIX}{digits}")
    }

    fn id(&self) -> String {
        euc_io::VerifyingKey::from_bytes(self.0.verifying_key().to_bytes())
            .map(|key| key.id())
            .unwrap_or_default()
    }

    /// Writes `bytes`, a package, to `path` signed with this key, and returns what was written.
    fn write_signed(&self, path: &Path, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let failed = |err: &dyn std::fmt::Display| format!("{}: {err}", path.display());
        fs::write(path, bytes).map_err(|err| failed(&err))?;
        euc_io::sign_package(path, self).map_err(|err| failed(&err))?;
        fs::read(path).map_err(|err| failed(&err))
    }
}

impl euc_io::PackageSigner for FixtureKey {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer;
        self.0.sign(message).to_bytes()
    }
}

/// `euc-package <args>`, built in release as `xtask package` builds it.
fn euc_package(engine: &Path) -> Command {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command
        .args(["run", "-q", "--release", "--manifest-path"])
        .arg(engine.join("Cargo.toml"))
        .args(["-p", "euc_package", "--bin", "euc-package", "--"])
        .stdin(Stdio::null());
    command
}

/// The game's repository, which `--key` must lie outside: the nearest folder above its workspace
/// with `.git`, else the workspace.
fn project_of(workspace: &Path) -> &Path {
    workspace
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(workspace)
}

/// The [`CONTENT_KEY_ENV`] value the build runs with: the fixture's own, `--key`'s as
/// `euc-package content-key` prints it, or none.
fn content_key(engine: &Path, args: &Args, project: &Path) -> Result<Option<String>, String> {
    if args.fixture {
        return Ok(Some(FixtureKey::trusted().value()));
    }
    let Some(key) = &args.key else {
        return Ok(None);
    };
    let output = euc_package(engine)
        .arg("content-key")
        .arg("--key")
        .arg(key)
        .arg("--project")
        .arg(project)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| format!("could not run cargo: {err}"))?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || !value.starts_with(CONTENT_KEY_PREFIX) {
        return Err(format!(
            "web: euc-package could not read the key {}",
            key.display()
        ));
    }
    Ok(Some(value))
}

/// Gives the build its content key, or takes the variable away, so a stray export never decides
/// what a game trusts (IO-37).
fn set_content_key(build: &mut Command, value: Option<&str>) {
    match value {
        Some(value) => build.env(CONTENT_KEY_ENV, value),
        None => build.env_remove(CONTENT_KEY_ENV),
    };
}

/// The wasm of a game built with a content key must carry it, or the game would check nothing.
fn check_wasm_key(wasm: &[u8], value: &str) -> Result<(), String> {
    if wasm
        .windows(value.len())
        .any(|window| window == value.as_bytes())
    {
        return Ok(());
    }
    Err("web: the game does not take its content key: add `desc.content_key = euc_client::content_key!();`".into())
}

/// Signs the packages `names` in the folder `dir`, copies of the cook's, which stay as they are.
fn sign_site(
    engine: &Path,
    args: &Args,
    project: &Path,
    dir: &Path,
    names: &[&str],
) -> Result<(), String> {
    let packages: Vec<PathBuf> = [PACKAGE, PACKAGE_ETC2]
        .into_iter()
        .filter(|name| names.contains(name))
        .map(|name| dir.join(name))
        .collect();
    if args.fixture {
        for package in &packages {
            euc_io::sign_package(package, &FixtureKey::trusted())
                .map_err(|err| format!("{}: {err}", package.display()))?;
        }
        return Ok(());
    }
    let Some(key) = &args.key else {
        return Ok(());
    };
    let status = euc_package(engine)
        .arg("sign-content")
        .arg("--key")
        .arg(key)
        .arg("--project")
        .arg(project)
        .args(&packages)
        .status()
        .map_err(|err| format!("could not run cargo: {err}"))?;
    if !status.success() {
        return Err("web: euc-package could not sign the content".into());
    }
    Ok(())
}

/// The release of a game built with a content key must report that its content is checked: the
/// key is read from the wasm as shipped, so a `wasm-opt` that broke it up shows here.
fn check_release_key(report: &str) -> Result<(), String> {
    let checked = format!("{CONTENT_SIGNATURE}checked with key ");
    if report.lines().any(|line| line.starts_with(&checked)) {
        return Ok(());
    }
    Err("web: the release's wasm carries no content key, though the game was built with one: its content would not be checked".into())
}

/// The `<meta name>` under which a page pins each package it names (IO-24):
/// `euc_package::web::CONTENT_DIGESTS_META` and `euc_client::CONTENT_DIGESTS_META`, the same
/// literal.
pub const CONTENT_DIGESTS_META: &str = "euc-content-digests";

/// The page's `euc-content-digests` meta for `pins` (URL, digest), on a line of its own.
pub fn digests_meta(pins: &[(String, euc_io::package::PackageDigest)]) -> String {
    let entries: Vec<String> = pins
        .iter()
        .map(|(url, digest)| format!("{url} {digest}"))
        .collect();
    format!(
        "<meta name=\"{CONTENT_DIGESTS_META}\" content=\"{}\">\n",
        entries.join("; ")
    )
}

/// `page` with its `euc-content-digests` meta lines replaced by one for `pins`, put before
/// `</head>`; with no pins, the meta is only removed.
pub fn with_digests_meta(page: &str, pins: &[(String, euc_io::package::PackageDigest)]) -> String {
    let tag = format!("<meta name=\"{CONTENT_DIGESTS_META}\"");
    let mut out: String = page
        .split_inclusive('\n')
        .filter(|line| !line.trim_start().starts_with(&tag))
        .collect();
    if !pins.is_empty() {
        out = out.replacen("</head>", &format!("{}</head>", digests_meta(pins)), 1);
    }
    out
}

/// Pins the dev page's packages (IO-24): when every package copied beside the page (`names`)
/// has a block hash table, as every `web-client` cook writes, the page at `index` names each
/// one's digest under its name beside the page, so the dev smoke plays the pinned path. Else
/// the page pins nothing, and one line says why.
fn pin_dev_page(index: &Path, dir: &Path, names: &[&str]) -> Result<(), String> {
    let mut pins = Vec::new();
    let mut unpinned = Vec::new();
    for name in [PACKAGE, PACKAGE_ETC2] {
        if !names.contains(&name) {
            continue;
        }
        match euc_io::PackageReader::open(&dir.join(name), euc_io::VerifyMode::Never)
            .and_then(|reader| reader.digest())
        {
            Ok(digest) => pins.push((name.to_string(), digest)),
            Err(err) => unpinned.push(format!("{name}: {err}")),
        }
    }
    if pins.is_empty() && unpinned.is_empty() {
        return Ok(());
    }
    if !unpinned.is_empty() {
        println!(
            "web: the content is not pinned (the page names no {CONTENT_DIGESTS_META}): {}",
            unpinned.join("; ")
        );
        return Ok(());
    }
    let page = fs::read_to_string(index).map_err(|err| format!("{}: {err}", index.display()))?;
    fs::write(index, with_digests_meta(&page, &pins))
        .map_err(|err| format!("{}: {err}", index.display()))?;
    for (name, digest) in &pins {
        println!("web: the page pins {name} to {digest}");
    }
    Ok(())
}

/// What a build wrote, with each file's size in bytes.
#[derive(Debug)]
pub struct Built {
    pub dir: PathBuf,
    pub files: Vec<(String, u64)>,
    /// The wasm carries a content key, which signed the folder's packages (IO-37).
    pub keyed: bool,
}

/// Builds the game the arguments name into their folder. `engine` is the engine workspace (the
/// folder holding its `Cargo.toml`), whose lock is read when the game's names no wasm-bindgen.
pub fn run(engine: &Path, args: &Args) -> Result<Built, String> {
    let cargo = || cargo_command(&args.cargo_env);
    let game = Game::read(cargo(), &args.manifest_path, args.bin.as_deref())?;
    check_tls(cargo(), &args.manifest_path, &game.name)?;
    let version = [game.workspace.join("Cargo.lock"), engine.join("Cargo.lock")]
        .iter()
        .find_map(|lock| fs::read_to_string(lock).ok().and_then(|t| wasm_bindgen_version(&t)))
        .ok_or("neither the game's Cargo.lock nor the engine's pins wasm-bindgen: does the game depend on euc_client?")?;
    check_wasm_bindgen(&version, installed_wasm_bindgen().as_deref())?;

    println!(
        "== web: {} ({}) for {TARGET} in release",
        game.name, game.bin
    );
    if let Some(problem) = wasm_c_compiler_problem() {
        return Err(format!("web: {problem}"));
    }
    let engine_target = crate::target_guard::target_dir(engine);
    let target = build_target(
        args,
        &engine_target,
        engine,
        &game.workspace,
        std::env::var_os("CARGO_TARGET_DIR").is_some_and(|dir| !dir.is_empty()),
    );
    let mut build = cargo();
    if let Some(dir) = &target {
        println!("== web: building in {}", dir.display());
        build.env("CARGO_TARGET_DIR", dir);
    }
    if args.debug_assertions || !args.gateway_cert_hashes.is_empty() {
        // The client honours the page's certificate hashes only with debug assertions
        // (KERN-45): a development build, still optimised.
        build.env("CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS", "true");
    }
    let project = project_of(&game.workspace);
    let key = content_key(engine, args, project)?;
    set_content_key(&mut build, key.as_deref());
    build.args(["build", "--release", "--target", TARGET, "--bin", &game.bin]);
    if args.no_default_features {
        build.arg("--no-default-features");
    }
    if !args.features.is_empty() {
        build.args(["--features", &args.features.join(",")]);
    }
    let status = build
        .arg("--manifest-path")
        .arg(&args.manifest_path)
        .status()
        .map_err(|err| format!("could not start cargo: {err}"))?;
    if !status.success() {
        return Err(format!(
            "web: cargo build for {TARGET} failed (libzstd is compiled for {TARGET} by clang, which must be on PATH: see CONTRIBUTING.md)"
        ));
    }
    let wasm = target
        .as_ref()
        .unwrap_or(&game.target_dir)
        .join(TARGET)
        .join("release")
        .join(format!("{}.wasm", game.bin));

    fs::create_dir_all(&args.out).map_err(|err| format!("{}: {err}", args.out.display()))?;
    println!("== web: wasm-bindgen {version} --target web");
    let status = Command::new("wasm-bindgen")
        .args([
            "--target",
            "web",
            "--no-typescript",
            "--out-name",
            "game",
            "--out-dir",
        ])
        .arg(&args.out)
        .arg(&wasm)
        .stdin(Stdio::null())
        .status()
        .map_err(|err| format!("could not start wasm-bindgen: {err}"))?;
    if !status.success() {
        return Err(format!("web: wasm-bindgen failed on {}", wasm.display()));
    }
    if let Some(value) = &key {
        let bound = args.out.join("game_bg.wasm");
        let bytes = fs::read(&bound).map_err(|err| format!("{}: {err}", bound.display()))?;
        check_wasm_key(&bytes, value)?;
    }
    let index = args.out.join("index.html");
    let gateway = args
        .gateway
        .as_deref()
        .map(|url| (url, args.gateway_cert_hashes.as_slice()));
    fs::write(&index, page_with(&game.name, gateway))
        .map_err(|err| format!("{}: {err}", index.display()))?;
    let mut names = vec!["index.html", "game.js", "game_bg.wasm"];
    if args.fixture
        && let Some(content) = &args.content
    {
        let bytes = fixture_package()?;
        if let Some(parent) = content.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
        }
        fs::write(content, bytes).map_err(|err| format!("{}: {err}", content.display()))?;
    }
    if let Some(content) = &args.content {
        let to = args.out.join(PACKAGE);
        fs::copy(content, &to).map_err(|err| format!("{}: {err}", content.display()))?;
        names.push(PACKAGE);
    }
    if let Some(content) = &args.content_etc2 {
        if args.content.is_none() {
            return Err(
                "--content-etc2 needs --content: the BC package is the fallback every adapter loads"
                    .into(),
            );
        }
        let to = args.out.join(PACKAGE_ETC2);
        fs::copy(content, &to).map_err(|err| format!("{}: {err}", content.display()))?;
        names.push(PACKAGE_ETC2);
    }
    sign_site(engine, args, project, &args.out, &names)?;
    pin_dev_page(&index, &args.out, &names)?;
    let files = names
        .into_iter()
        .map(|name| {
            let len = fs::metadata(args.out.join(name)).map_or(0, |m| m.len());
            (name.to_string(), len)
        })
        .collect();
    Ok(Built {
        dir: args.out.clone(),
        files,
        keyed: key.is_some(),
    })
}

/// Writes the web release of the folder `built` into `release` with `euc-package package --target
/// web`, built in release as `xtask package` builds it (PKG-24). The fixture's release folder is
/// xtask's own, under the target folder, so it is replaced; any other must not exist yet.
pub fn package(engine: &Path, args: &Args, built: &Built, release: &Path) -> Result<(), String> {
    if args.fixture && release.exists() {
        fs::remove_dir_all(release).map_err(|err| format!("{}: {err}", release.display()))?;
    }
    println!("== web: euc-package package --target web");
    let output = euc_package(engine)
        .args(["package", "--target", "web", "--site"])
        .arg(&built.dir)
        .arg("--out")
        .arg(release)
        .arg("--manifest-path")
        .arg(&args.manifest_path)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| format!("could not run cargo: {err}"))?;
    let report = String::from_utf8_lossy(&output.stdout);
    print!("{report}");
    if !output.status.success() {
        return Err(format!(
            "web: euc-package could not write the web release {}",
            release.display()
        ));
    }
    if built.keyed {
        check_release_key(&report)?;
    }
    Ok(())
}

/// The folder under the engine's target folder that holds each outside game's web build.
pub const GAME_TARGETS: &str = "web-games";

/// Where cargo builds a game's wasm, as `CARGO_TARGET_DIR` for the build, or `None` to leave it
/// to cargo (VER-58):
///
/// 1. `--target-dir`, made absolute against the current folder;
/// 2. else `None` when `CARGO_TARGET_DIR` is set, in the process (`env_target`) or in the
///    build's own variables, or when the game is in the engine's workspace (the fixtures), whose
///    target cargo already picks;
/// 3. else `<engine target>/web-games/<workspace folder>-<hash>`: one folder per game
///    workspace, keyed by its folder's name and a hash of its path. It stays between runs, so a
///    rebuild is incremental, and no game builds in its own `target/`, which fails on a mount
///    that may not run programs (build scripts run from the target folder). This overrides a
///    `build.target-dir` in the game's own cargo config; `--target-dir` keeps one.
pub fn build_target(
    args: &Args,
    engine_target: &Path,
    engine: &Path,
    workspace: &Path,
    env_target: bool,
) -> Option<PathBuf> {
    if let Some(dir) = &args.target_dir {
        return Some(if dir.is_absolute() {
            dir.clone()
        } else {
            std::env::current_dir().unwrap_or_default().join(dir)
        });
    }
    let in_env = env_target
        || args
            .cargo_env
            .iter()
            .any(|(key, value)| key == "CARGO_TARGET_DIR" && !value.is_empty());
    let canon = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if in_env || canon(workspace) == canon(engine) {
        return None;
    }
    Some(
        engine_target
            .join(GAME_TARGETS)
            .join(game_key(&canon(workspace))),
    )
}

/// `<folder name>-<16 hex digits>`: a game workspace's folder name, cut to letters, digits, `-`
/// and `_`, and FNV-1a of its full path, so two games of one name in different places build
/// apart.
fn game_key(workspace: &Path) -> String {
    let name: String = workspace
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in workspace.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(
        "{}-{hash:016x}",
        if name.is_empty() { "game" } else { &name }
    )
}

/// The game crate's name, the binary to build and where Cargo puts it, from `cargo metadata`.
struct Game {
    name: String,
    bin: String,
    workspace: PathBuf,
    target_dir: PathBuf,
}

/// A cargo command (`CARGO`, else `cargo`) with no terminal input and `env` set.
fn cargo_command(env: &[(String, OsString)]) -> Command {
    let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    command.stdin(Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    command
}

impl Game {
    fn read(mut command: Command, manifest: &Path, bin: Option<&str>) -> Result<Self, String> {
        let output = command
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(manifest)
            .output()
            .map_err(|err| format!("could not start cargo metadata: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "cargo metadata on {} failed: {}",
                manifest.display(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let meta: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|err| format!("cargo metadata gave no JSON: {err}"))?;
        let manifest =
            fs::canonicalize(manifest).map_err(|err| format!("{}: {err}", manifest.display()))?;
        let package = meta["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| {
                p["manifest_path"]
                    .as_str()
                    .and_then(|path| fs::canonicalize(path).ok())
                    .is_some_and(|path| path == manifest)
            })
            .ok_or_else(|| format!("{} is not a package manifest", manifest.display()))?;
        let name = package["name"].as_str().unwrap_or_default().to_string();
        let bins: Vec<&str> = package["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                t["kind"]
                    .as_array()
                    .is_some_and(|k| k.iter().any(|k| k == "bin"))
            })
            .filter_map(|t| t["name"].as_str())
            .collect();
        let bin = pick_bin(&name, &bins, bin)?;
        let path = |key: &str| PathBuf::from(meta[key].as_str().unwrap_or_default());
        Ok(Self {
            name,
            bin,
            workspace: path("workspace_root"),
            target_dir: path("target_directory"),
        })
    }
}

/// Refuses a game whose browser build links TLS (BUILD-31): its workspace resolved for
/// [`TARGET`] (`server::web_resolve`), from the game package with its default features.
fn check_tls(mut command: Command, manifest: &Path, game: &str) -> Result<(), String> {
    let output = command
        .args([
            "metadata",
            "--format-version",
            "1",
            "--filter-platform",
            TARGET,
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .output()
        .map_err(|err| format!("could not start cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata --filter-platform {TARGET} on {} failed: {}",
            manifest.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let meta: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("cargo metadata gave no JSON: {err}"))?;
    let dir = manifest
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let meta = crate::server::web_resolve(meta, dir)?;
    crate::server::check_web_game(&meta, game).map_err(|err| format!("web: {err}"))
}

/// The binary to build: the one asked for, else the only one, else the one named like the
/// package.
fn pick_bin(package: &str, bins: &[&str], asked: Option<&str>) -> Result<String, String> {
    match (asked, bins) {
        (Some(asked), _) if bins.contains(&asked) => Ok(asked.to_string()),
        (Some(asked), _) => Err(format!(
            "{package} has no binary {asked}; it has: {}",
            bins.join(", ")
        )),
        (None, [only]) => Ok((*only).to_string()),
        (None, _) if bins.contains(&package) => Ok(package.to_string()),
        (None, []) => Err(format!("{package} has no binary to build for the browser")),
        (None, _) => Err(format!(
            "{package} has several binaries; pick one with --bin ({})",
            bins.join(", ")
        )),
    }
}

/// The `wasm-bindgen` version a `Cargo.lock` pins.
pub fn wasm_bindgen_version(lock: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "name = \"wasm-bindgen\"" {
            let version = lines.next()?.trim();
            return version
                .strip_prefix("version = \"")
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_string);
        }
    }
    None
}

/// Checks the installed `wasm-bindgen --version` output against the pinned version: the
/// command line and the crate must match exactly, or the bound module fails to load. xtask never
/// installs it; the error says how.
pub fn check_wasm_bindgen(pinned: &str, installed: Option<&str>) -> Result<(), String> {
    let install = format!("cargo install wasm-bindgen-cli --version {pinned} --locked");
    let found = installed.and_then(|out| out.split_whitespace().nth(1));
    match found {
        Some(found) if found == pinned => Ok(()),
        Some(found) => Err(format!(
            "wasm-bindgen {found} is installed but the game pins {pinned}; they must match. Run:\n  {install}"
        )),
        None => Err(format!(
            "wasm-bindgen is not installed (the game pins {pinned}). Run:\n  {install}"
        )),
    }
}

/// The page that plays the game: a full-page canvas the client takes (`euc-canvas`), a loading
/// line, and the bound module. Nothing outside the folder. The loading line is the client's once
/// the module runs: it shows the content package's download, goes when the game has started,
/// and says why when it could not (IO-16); the page writes to it only when the module itself
/// fails to load.
#[cfg(test)]
pub fn page(title: &str) -> String {
    page_with(title, None)
}

/// `page`, naming a WebTransport gateway and its development certificate hashes in the metas
/// a browser client reads (`euc_client::WebGateway::from_page`, KERN-45).
pub fn page_with(title: &str, gateway: Option<(&str, &[String])>) -> String {
    let mut metas = String::new();
    if let Some((url, hashes)) = gateway {
        metas.push_str(&format!(
            "<meta name=\"euc-gateway\" content=\"{}\">\n",
            escape(url)
        ));
        if !hashes.is_empty() {
            metas.push_str(&format!(
                "<meta name=\"euc-gateway-cert-hashes\" content=\"{}\">\n",
                escape(&hashes.join(","))
            ));
        }
    }
    PAGE.replace("{title}", &escape(title))
        .replace("{gateway}\n", &metas)
}

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no">
{gateway}
<title>{title}</title>
<link rel="icon" href="data:,">
<style>
html, body { margin: 0; height: 100%; overflow: hidden; background: #000; touch-action: none; overscroll-behavior: none; -webkit-user-select: none; user-select: none; -webkit-touch-callout: none; -webkit-tap-highlight-color: transparent; }
#euc-canvas { display: block; width: 100%; height: 100%; outline: none; touch-action: none; }
#euc-status { position: fixed; left: 1em; bottom: 1em; color: #ccc; font: 14px system-ui, sans-serif; }
</style>
</head>
<body>
<canvas id="euc-canvas" tabindex="0"></canvas>
<p id="euc-status">Loading {title}...</p>
<script type="module">
import init from "./game.js";
const status = document.getElementById("euc-status");
const canvas = document.getElementById("euc-canvas");
canvas.focus();
// Off the canvas, a long press opens no menu and a pinch does not zoom; on it the engine decides.
document.addEventListener("contextmenu", (e) => { if (e.target !== canvas) e.preventDefault(); });
document.addEventListener("gesturestart", (e) => e.preventDefault());
init().catch((err) => {
  status.textContent = "The game could not start: " + err;
  console.error(err);
});
</script>
</body>
</html>
"#;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Serves `dir` on `127.0.0.1:port` until the process stops, or on `listen` when the person
/// asked for it (`--listen`, VER-60: a phone on the same network). Without it, it never binds a
/// public address.
pub fn serve(dir: &Path, port: u16, on: Option<IpAddr>) -> Result<(), String> {
    let address = on.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let listener = TcpListener::bind(SocketAddr::new(address, port))
        .map_err(|err| format!("could not listen on {address}:{port}: {err}"))?;
    if address.is_loopback() {
        println!(
            "web: serving {} on http://{}/ (Ctrl+C stops)",
            dir.display(),
            SocketAddr::new(address, port)
        );
        listen(&listener, dir, true);
        return Ok(());
    }
    println!(
        "web: listening on {address}:{port}, beyond this machine: anyone on the network can load the page"
    );
    let url = if address.is_unspecified() {
        format!("http://<this machine's LAN address>:{port}/")
    } else {
        format!("http://{}/", SocketAddr::new(address, port))
    };
    println!(
        "web: serving {} on {url} (Ctrl+C stops; at most {WIDE_CONNECTIONS} connections at once)",
        dir.display()
    );
    println!(
        "web: a LAN address is not a secure context, so the page has no WebGPU there and runs on WebGL2; for WebGPU on a phone use `adb reverse` (localhost) or an HTTPS host"
    );
    listen_limited(
        &listener,
        dir,
        true,
        Caching::NoStore,
        Some(WIDE_CONNECTIONS),
    );
    Ok(())
}

/// The most connections `serve` answers at once when it listens beyond loopback (`--listen`);
/// one past it is closed unanswered.
pub(crate) const WIDE_CONNECTIONS: usize = 64;

/// The most bytes a request's line and headers may take; a longer head is answered 431.
pub(crate) const HEAD_CAP: u64 = 16 * 1024;

/// Answers every connection `listener` takes, each on its own thread: a browser opens
/// connections it may never send a request on (preconnects), and one of those must not hold up
/// the page's requests. A connection that sends nothing for `IDLE` is dropped.
pub(crate) fn listen(listener: &TcpListener, dir: &Path, report: bool) {
    listen_with(listener, dir, report, Caching::NoStore);
}

/// How the loopback server tells the browser to cache what it sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caching {
    /// `no-store` for everything: every smoke run loads afresh.
    NoStore,
    /// As a static host serves a web release (VER-52's warm runs): content-hashed files
    /// (`game.<16 hex>.js`, PKG-24) `public, max-age=31536000, immutable`, the page and anything
    /// else `no-cache`.
    Static,
}

/// The `Cache-Control` value for `name` under `caching`.
pub(crate) fn cache_control(name: &str, caching: Caching) -> &'static str {
    match caching {
        Caching::NoStore => "no-store",
        Caching::Static if content_hashed(name) => "public, max-age=31536000, immutable",
        Caching::Static => "no-cache",
    }
}

/// Whether a file name carries a content hash the way PKG-24's `hashed_name` writes it: 16 hex
/// digits between dots before the extension.
fn content_hashed(name: &str) -> bool {
    let name = name.rsplit('/').next().unwrap_or(name);
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() >= 3
        && parts[1..parts.len() - 1]
            .iter()
            .any(|p| p.len() == 16 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// [`listen`] with a choice of caching.
pub(crate) fn listen_with(listener: &TcpListener, dir: &Path, report: bool, caching: Caching) {
    listen_limited(listener, dir, report, caching, None);
}

/// [`listen_with`], answering at most `limit` connections at once when it is given: one past it
/// is closed unanswered.
fn listen_limited(
    listener: &TcpListener,
    dir: &Path,
    report: bool,
    caching: Caching,
    limit: Option<usize>,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    const IDLE: std::time::Duration = std::time::Duration::from_secs(10);
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Some(limit) = limit
                    && open.load(Ordering::Acquire) >= limit
                {
                    if report {
                        eprintln!("web: {limit} connections open; closed one more");
                    }
                    drop(stream);
                    continue;
                }
                open.fetch_add(1, Ordering::AcqRel);
                let open = Arc::clone(&open);
                let dir = dir.to_path_buf();
                std::thread::spawn(move || {
                    let answered = stream
                        .set_read_timeout(Some(IDLE))
                        .map_err(|err| err.to_string())
                        .and_then(|()| answer(stream, &dir, caching));
                    open.fetch_sub(1, Ordering::AcqRel);
                    if let (Err(err), true) = (answered, report) {
                        eprintln!("web: {err}");
                    }
                });
            }
            Err(err) if report => eprintln!("web: {err}"),
            Err(_) => {}
        }
    }
}

/// The bytes `start..end` of `source`: a seek to `start` and a read of exactly that many bytes.
pub(crate) fn read_range<R: Read + Seek>(
    source: &mut R,
    start: u64,
    end: u64,
) -> std::io::Result<Vec<u8>> {
    source.seek(SeekFrom::Start(start))?;
    let mut body = vec![0u8; end.saturating_sub(start) as usize];
    source.read_exact(&mut body)?;
    Ok(body)
}

/// Answers one request on `stream` with the file it names under `dir`.
/// A request's line and the headers the server reads.
#[derive(Debug, Default, PartialEq, Eq)]
struct Head {
    request: String,
    accepts: String,
    range: Option<String>,
}

/// Reads a request's line and headers to the blank line from `source`, reading no more than
/// [`HEAD_CAP`] bytes: `Ok(None)` when the head passes it.
fn read_head(source: impl Read) -> Result<Option<Head>, String> {
    let mut reader = BufReader::new(source.take(HEAD_CAP));
    let mut head = Head::default();
    let mut used = reader
        .read_line(&mut head.request)
        .map_err(|err| err.to_string())?;
    // Read the headers to the blank line, so the client sees its request taken.
    let mut header = String::new();
    loop {
        let n = reader
            .read_line(&mut header)
            .map_err(|err| err.to_string())?;
        used += n;
        // The cap reached before a whole line: the head is too long.
        if used as u64 >= HEAD_CAP && !header.ends_with('\n') {
            return Ok(None);
        }
        if n <= 2 {
            return Ok(Some(head));
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("accept-encoding") {
                head.accepts = value.trim().to_string();
            }
            if name.trim().eq_ignore_ascii_case("range") {
                head.range = Some(value.trim().to_string());
            }
        }
        header.clear();
    }
}

fn answer(mut stream: TcpStream, dir: &Path, caching: Caching) -> Result<(), String> {
    let Some(Head {
        request,
        accepts,
        range,
    }) = read_head(&stream)?
    else {
        stream
            .write_all(
                b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .map_err(|err| err.to_string())?;
        return Err(format!(
            "a request head over {HEAD_CAP} bytes: answered 431"
        ));
    };
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut encoding = None;
    let mut content_range = String::new();
    let (status, kind, body) = match (method, file_for(dir, target)) {
        // A range of the file itself, never of a precompressed copy: a browser reads a package
        // in range chunks a chunk at a time (IO-17).
        // Only the range is read, never the whole file (VER-52: a package of hundreds of MB read
        // whole for every chunk inflated a page's first frame).
        ("GET" | "HEAD", Some(path)) if range.is_some() => match fs::File::open(&path) {
            Ok(mut file) => {
                let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                match range.as_deref().and_then(|r| byte_range(r, len)) {
                    Some(bytes) => match read_range(&mut file, bytes.start, bytes.end) {
                        Ok(body) => {
                            content_range = format!(
                                "Content-Range: bytes {}-{}/{len}\r\n",
                                bytes.start,
                                bytes.end - 1
                            );
                            ("206 Partial Content", mime(&path), body)
                        }
                        Err(_) => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
                    },
                    None => {
                        content_range = format!("Content-Range: bytes */{len}\r\n");
                        ("416 Range Not Satisfiable", "text/plain", Vec::new())
                    }
                }
            }
            Err(_) => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
        },
        ("GET" | "HEAD", Some(path)) => {
            let (sent, coding) = precompressed(&path, &accepts);
            encoding = coding;
            match fs::read(&sent) {
                Ok(body) => ("200 OK", mime(&path), body),
                Err(_) => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
            }
        }
        ("GET" | "HEAD", None) => ("404 Not Found", "text/plain", b"not found\n".to_vec()),
        _ => (
            "405 Method Not Allowed",
            "text/plain",
            b"GET only\n".to_vec(),
        ),
    };
    let encoding = match (status, encoding) {
        ("200 OK", Some(coding)) => format!("Content-Encoding: {coding}\r\n"),
        _ => String::new(),
    };
    let cache = cache_control(target.split('?').next().unwrap_or(target), caching);
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{encoding}{content_range}Content-Length: {}\r\nAccept-Ranges: bytes\r\nVary: Accept-Encoding\r\nCache-Control: {cache}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|err| err.to_string())?;
    if method != "HEAD" {
        stream.write_all(&body).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// The bytes one `Range` header value (`bytes=a-b`, `bytes=a-` or `bytes=-n`) names in a file of
/// `len` bytes, or `None` for a range the server does not satisfy (several ranges among them).
fn byte_range(value: &str, len: u64) -> Option<std::ops::Range<u64>> {
    let spec = value.strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    let (start, end) = match (first.trim(), last.trim()) {
        ("", suffix) => {
            let n: u64 = suffix.parse().ok()?;
            (len.checked_sub(n.min(len))?, len)
        }
        (first, "") => (first.parse().ok()?, len),
        (first, last) => (
            first.parse().ok()?,
            last.parse::<u64>().ok()?.saturating_add(1).min(len),
        ),
    };
    (start < end).then_some(start..end)
}

/// The file to send for `path` and its `Content-Encoding`: the `.br` or `.gz` a web release keeps
/// beside it (PKG-24) when `accepts` (the request's `Accept-Encoding`) takes that coding, brotli
/// first, else the file itself.
fn precompressed(path: &Path, accepts: &str) -> (PathBuf, Option<&'static str>) {
    let takes = |coding: &str| {
        accepts.split(',').any(|part| {
            let mut fields = part.split(';').map(str::trim);
            let refused = |field: &str| {
                field
                    .strip_prefix("q=")
                    .and_then(|q| q.trim().parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            };
            fields
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(coding))
                && !fields.any(refused)
        })
    };
    for (coding, suffix) in [("br", ".br"), ("gzip", ".gz")] {
        let packed = PathBuf::from(format!("{}{suffix}", path.display()));
        if takes(coding) && packed.is_file() {
            return (packed, Some(coding));
        }
    }
    (path.to_path_buf(), None)
}

/// The file a request target names under `dir`, or `None` when it would leave the folder.
fn file_for(dir: &Path, target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next()?.trim_start_matches('/');
    let path = if path.is_empty() || path.ends_with('/') {
        format!("{path}index.html")
    } else {
        path.to_string()
    };
    let relative = Path::new(&path);
    relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| dir.join(relative))
}

/// The `Content-Type` for a file the folder holds. A browser compiles a module streamed from
/// `fetch` only when it is served as `application/wasm`.
fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    }
}

/// The size of the smoke's browser window, in CSS pixels.
const SMOKE_WINDOW: (u32, u32) = (960, 540);
/// The page's viewport in the first run, in CSS pixels at a device pixel ratio of 1, set through
/// CDP so it does not depend on what the window's chrome takes from [`SMOKE_WINDOW`]: Chrome for
/// Testing's headless window left 960x340, Playwright's Chromium 960x397 (the P4m container's
/// red ci after #907). It is the approved golden's size, so the golden still compares.
const SMOKE_VIEWPORT: (u32, u32) = (960, 340);
/// The second viewport the smoke plays at, in CSS pixels, and its device pixel ratio: another
/// shape, and a canvas drawn at twice its CSS size (PLAT-26).
const SMOKE_RESIZED: (u32, u32, u32) = (640, 480, 2);
/// Frames the smoke waits after the game starts, and after each key event.
const SMOKE_FRAMES: u32 = 30;
/// How long the game may take to start in the browser, in milliseconds.
const SMOKE_START_MS: u32 = 60_000;

/// What the smoke needs that this machine lacks, or `None`: a Chromium, the wasm32 target,
/// `clang` and the pinned `wasm-bindgen-cli`. `xtask ci` skips the step for this only with
/// `--allow-missing chromium`.
pub fn smoke_missing(engine: &Path) -> Option<String> {
    smoke_missing_for(engine, true)
}

/// What the browser smoke lacks, as [`smoke_missing`], and when Chromium is the only thing
/// missing, the line that names `--smoke --no-browser`, which needs no browser (VER-55).
pub fn smoke_missing_with_hint(engine: &Path) -> Option<String> {
    let missing = smoke_missing(engine)?;
    if smoke_missing_for(engine, false).is_none() {
        return Some(format!("{missing}\n{NO_BROWSER_HINT}"));
    }
    Some(missing)
}

/// Names the no-browser smoke where Chromium is missing.
pub const NO_BROWSER_HINT: &str = "without a browser, `cargo run -p xtask -- web --smoke --no-browser` (add `--package` for the web release) builds the page and checks its wasm against its JS without playing it";

/// What the smoke needs that this machine lacks, or `None`; a Chromium only when `browser`
/// (`--smoke --no-browser` needs none, VER-55).
pub fn smoke_missing_for(engine: &Path, browser: bool) -> Option<String> {
    let mut missing = Vec::new();
    if browser && crate::cdp::find_chromium().is_none() {
        missing.push(
            "no Chromium (set CHROME, put chromium or google-chrome on PATH, or install Playwright's)"
                .to_string(),
        );
    }
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .current_dir(engine)
        .output()
        .ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    if !sysroot.is_some_and(|root| root.join("lib/rustlib").join(TARGET).is_dir()) {
        missing.push(format!("no {TARGET} target (rustup target add {TARGET})"));
    }
    if let Some(problem) = wasm_c_compiler_problem() {
        missing.push(problem);
    }
    let pinned = fs::read_to_string(engine.join("Cargo.lock"))
        .ok()
        .and_then(|lock| wasm_bindgen_version(&lock))
        .unwrap_or_default();
    if let Err(err) = check_wasm_bindgen(&pinned, installed_wasm_bindgen().as_deref()) {
        missing.push(err.replace('\n', " "));
    }
    (!missing.is_empty()).then(|| missing.join("; "))
}

/// The C compiler the `cc` crate uses for wasm32, as it chooses it: `CC_wasm32_unknown_unknown`,
/// `CC_wasm32-unknown-unknown` or `TARGET_CC` when set, otherwise `clang`.
fn wasm_c_compiler() -> String {
    [
        "CC_wasm32_unknown_unknown",
        "CC_wasm32-unknown-unknown",
        "TARGET_CC",
    ]
    .iter()
    .find_map(|var| std::env::var(var).ok().filter(|v| !v.trim().is_empty()))
    .unwrap_or_else(|| "clang".to_string())
}

/// Why the wasm32 C compiler cannot build libzstd (`zstd-sys`), with the install line for this
/// OS, or `None` when it can. `xtask web` checks this before building, so a missing clang is
/// named up front rather than deep in a cargo error.
pub fn wasm_c_compiler_problem() -> Option<String> {
    let cc = wasm_c_compiler();
    let targets = Command::new(&cc)
        .arg("-print-targets")
        .stderr(Stdio::null())
        .output();
    let state = match targets {
        Err(_) => CcState::Missing,
        Ok(out) if out.status.success() => {
            if String::from_utf8_lossy(&out.stdout).contains("wasm32") {
                CcState::Ready
            } else {
                CcState::NoWasm
            }
        }
        // An old clang without `-print-targets`: let the build find out.
        Ok(_) => CcState::Ready,
    };
    clang_hint(&cc, state, std::env::consts::OS)
}

/// What the probe found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CcState {
    Ready,
    Missing,
    NoWasm,
}

/// The message for a compiler state on an OS, or `None` when it is ready.
fn clang_hint(cc: &str, state: CcState, os: &str) -> Option<String> {
    let what = match state {
        CcState::Ready => return None,
        CcState::Missing => format!("no `{cc}` on PATH"),
        CcState::NoWasm => format!("`{cc}` has no wasm32 target"),
    };
    let install = match os {
        "windows" => {
            "install LLVM (`winget install LLVM.LLVM`), add `C:\\Program Files\\LLVM\\bin` to PATH \
             and open a new terminal"
        }
        "macos" => {
            "Apple's clang has no wasm32 target: `brew install llvm`, then put \
             `$(brew --prefix llvm)/bin` first on PATH"
        }
        _ => "install clang (`apt-get install clang` on Debian or Ubuntu)",
    };
    Some(format!(
        "{what}; it compiles libzstd for wasm32: {install} (CONTRIBUTING.md, \"Setting up\")"
    ))
}

fn installed_wasm_bindgen() -> Option<String> {
    Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Extra Chromium switches for a smoke run, split on whitespace, for a person trying a machine
/// whose GPU the defaults miss. The run prints them, so a pass with them is never mistaken for a
/// pass with the defaults.
pub const SMOKE_SWITCHES_VAR: &str = "EUC_SMOKE_CHROME_ARGS";

/// Whether [`SMOKE_SWITCHES_VAR`] chose extra switches for this run, so the golden may meet an
/// adapter other than ci's ([`golden_verdict`]).
pub fn smoke_switches_overridden() -> bool {
    !smoke_extra_switches().is_empty()
}

fn smoke_extra_switches() -> Vec<String> {
    std::env::var(SMOKE_SWITCHES_VAR)
        .map(|v| v.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The limits a golden compare uses (VER-43): the golden was taken on SwiftShader, so a hardware
/// adapter's shot is held to `verify.golden.hardware_image_*` instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoldenLimits {
    /// `verify.golden.image_*`, the golden's own adapter.
    Software,
    /// `verify.golden.hardware_image_*` (`euc-verify flip --hardware`).
    Hardware,
}

/// What the fixture's golden does with a smoke run's WebGL2 shot (VER-31; the #907 review's R1;
/// VER-43).
#[derive(Debug, PartialEq, Eq)]
pub enum GoldenVerdict {
    /// A shot at the golden's size from a named adapter: compare by FLIP within these limits.
    Compare(GoldenLimits),
    /// Not comparable, and not a failure: the reason, for one log line.
    Skip(String),
    /// SwiftShader on Linux at another size: the golden's own platform changed.
    Fail(String),
}

/// The fixture's golden must be there (VER-36): without it the smoke fails, naming the path and
/// the shot a person would approve.
pub fn golden_present(golden: &Path, shot: &Path) -> Result<(), String> {
    if golden.is_file() {
        return Ok(());
    }
    Err(format!(
        "no golden at {}: the fixture's approved golden is missing; a person approves one from {}",
        golden.display(),
        shot.display()
    ))
}

/// Whether an adapter line names a software adapter: SwiftShader, of type `cpu`.
fn software_adapter(adapter: &str) -> bool {
    adapter.contains("SwiftShader") && adapter.contains("(cpu")
}

/// The golden came from SwiftShader on Linux at its own size, which is where ci runs. Such a shot
/// is compared within the golden's limits, and so is SwiftShader at that size on any OS. On Linux a
/// SwiftShader shot of another size fails, and so does a missing or hardware adapter line, unless
/// [`SMOKE_SWITCHES_VAR`] chose the switches (`overridden`; the #907 review's E2): ci's default
/// switches always give SwiftShader there, so anything else means the run changed under the
/// golden. A named hardware adapter at the golden's size off Linux, or on Linux under the
/// override, is compared within the hardware limits (VER-43; the fixture is flat axis-aligned
/// quads, so a GPU should come close). Anything else (an unnamed adapter, or a shot of another
/// size off Linux, where the page's canvas is not the golden's size) is skipped with a line naming
/// the adapter and size.
pub fn golden_verdict(
    adapter: Option<&str>,
    shot: (u32, u32),
    golden: (u32, u32),
    linux: bool,
    overridden: bool,
) -> GoldenVerdict {
    let name = adapter
        .map(|line| line.trim_start_matches(ADAPTER_LINE).trim())
        .unwrap_or("an adapter it did not name");
    let software = adapter.is_some_and(software_adapter);
    let size = |(w, h): (u32, u32)| format!("{w}x{h}");
    if software && shot == golden {
        return GoldenVerdict::Compare(GoldenLimits::Software);
    }
    if software && linux {
        return GoldenVerdict::Fail(format!(
            "the WebGL2 shot is {}, not the golden's {} on SwiftShader on Linux, where the golden was taken",
            size(shot),
            size(golden)
        ));
    }
    if linux && !overridden {
        return GoldenVerdict::Fail(format!(
            "the WebGL2 run drew on {name}, not SwiftShader, on Linux with the default switches, so the golden cannot be compared; set {SMOKE_SWITCHES_VAR} to run on another adapter on purpose"
        ));
    }
    if adapter.is_some() && !software && shot == golden {
        return GoldenVerdict::Compare(GoldenLimits::Hardware);
    }
    GoldenVerdict::Skip(format!(
        "golden not compared: the WebGL2 run drew on {name}, {}; the golden is SwiftShader's at {} (Linux)",
        size(shot),
        size(golden)
    ))
}

/// The graphics API a smoke run's page draws with (RHI-34).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageGpu {
    /// Chromium with `--enable-unsafe-webgpu`, which headless Chromium needs for WebGPU, on
    /// ANGLE's Vulkan backend on Linux (VER-40): on SwiftShader's GL, headless Chrome refuses
    /// every buffer map of a device once it has drawn to a canvas ("A valid external Instance
    /// reference no longer exists"), so the page could not read its own frame.
    WebGpu,
    /// Chromium with `--disable-features=WebGPU`, so the page falls back to WebGL2 even in a
    /// Chromium that turns WebGPU on by default.
    Gl,
}

impl PageGpu {
    /// The Chromium switch that picks this API.
    pub fn switch(self) -> &'static str {
        match self {
            PageGpu::WebGpu => "--enable-unsafe-webgpu",
            PageGpu::Gl => "--disable-features=WebGPU",
        }
    }

    /// Every Chromium switch the run starts with: [`PageGpu::switch`], and the ANGLE backend of
    /// the machine's own GPU (for WebGL2 only on Windows and macOS). On Linux that is Vulkan, under which a page can map its
    /// buffers (SwiftShader's Vulkan in a container). On Windows and macOS it is D3D11 or Metal:
    /// without one, `Browser::launch` falls back to SwiftShader's GL, and Chrome then gives the page
    /// no WebGPU adapter on a real GPU (VER-40, Windows).
    pub fn switches(self) -> &'static [&'static str] {
        match self {
            PageGpu::WebGpu if cfg!(target_os = "linux") => &[
                "--enable-unsafe-webgpu",
                "--use-angle=vulkan",
                "--enable-features=Vulkan",
            ],
            PageGpu::WebGpu if cfg!(windows) => &["--enable-unsafe-webgpu", "--use-angle=d3d11"],
            PageGpu::WebGpu if cfg!(target_os = "macos") => {
                &["--enable-unsafe-webgpu", "--use-angle=metal"]
            }
            PageGpu::WebGpu => &["--enable-unsafe-webgpu"],
            // A person's run on Windows or macOS checks the WebGL2 fallback on the real GPU too
            // (RHI-34); elsewhere it stays on SwiftShader's GL, which needs no GPU.
            PageGpu::Gl if cfg!(windows) => &["--disable-features=WebGPU", "--use-angle=d3d11"],
            PageGpu::Gl if cfg!(target_os = "macos") => {
                &["--disable-features=WebGPU", "--use-angle=metal"]
            }
            PageGpu::Gl => &["--disable-features=WebGPU"],
        }
    }

    /// The backend `euc_client` names in its console line once the page's device lands.
    pub fn backend(self) -> &'static str {
        match self {
            PageGpu::WebGpu => "webgpu",
            PageGpu::Gl => "gl",
        }
    }
}

/// The console line `euc_client` writes once the page's device lands, naming its backend.
const BACKEND_LINE: &str = "euc: gpu backend ";
/// The console line `euc_client` writes once the page's device lands, naming its adapter, its
/// type and its driver (VER-40 C1). Its adapter retries share the prefix and are not it.
const ADAPTER_LINE: &str = "euc: gpu adapter ";

/// The page's adapter lines ([`ADAPTER_LINE`], not its retries).
fn adapter_lines(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .map(String::as_str)
        .filter(|line| {
            line.starts_with(ADAPTER_LINE) && !line.starts_with("euc: gpu adapter retry")
        })
        .collect()
}

/// The console line `euc_client` writes once a page has recovered from a lost device.
const RECOVERED_LINE: &str = "euc: gpu device recovered";
/// The fixture's validation-error count line, before its device loss and after the recovery.
const VALIDATION_LINE: &str = "euc: validation errors ";
/// The fixture's line from the frame that drew the marker after the right arrow reached it.
const KEY_LINE: &str = "euc: the key reached the game (frame ";
/// The fixture's frame count line, before its device loss and after the recovery.
const FRAMES_LINE: &str = "euc: frames drawn ";
/// What a WebGPU run prints when its shots are blank, so every log says what it did not check.
pub const WEBGPU_PIXELS_NOT_JUDGED: &str = "web smoke: WebGPU pixels not judged (the shot was blank: headless Chrome may not composite a WebGPU canvas); a game's page does not check its own frames (VER-40)";
/// What the fixture's WebGPU run prints instead: its own frame checks judged its pixels.
pub const WEBGPU_SHOT_NOT_JUDGED: &str = "web smoke: WebGPU screenshot not judged (the shot was blank: headless Chrome may not composite a WebGPU canvas); the page's frame checks judged its pixels (VER-40)";
/// The prefix of `euc_client`'s frame check lines (VER-40).
const FRAME_CHECK_LINE: &str = "euc: frame check ";
/// How far a checked colour may be from the one the fixture draws, per channel.
const FRAME_CHECK_TOLERANCE: u8 = 8;
/// How far the WebGL2 screenshot's colour may be from the page's check of the same pixel.
const SHOT_CHECK_TOLERANCE: u8 = 2;
/// How many times the smoke waits [`SMOKE_FRAMES`] frames for the key's frame check.
const SMOKE_CHECK_TRIES: u32 = 10;

/// Whether [`look`] judges a screenshot's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pixels {
    /// Always (the WebGL2 run).
    Judge,
    /// Only when the shot is not one flat colour (the WebGPU run, RHI-34): a Chromium that
    /// composites a WebGPU canvas then tightens the check with no change here.
    IfDrawn,
}
/// How many times the smoke waits [`SMOKE_FRAMES`] frames for the fixture's recovery.
const SMOKE_RECOVERY_TRIES: u32 = 40;

/// What a smoke saw.
#[derive(Debug)]
pub struct Smoke {
    /// The WebGL2 run's screenshot, the one VER-36's golden compares.
    pub shot: PathBuf,
    /// The WebGL2 run's screenshot at the second viewport ([`SMOKE_RESIZED`]), beside `shot`.
    pub resized: PathBuf,
    /// The WebGL2 run's adapter line (`euc: gpu adapter ...`), which decides whether the golden
    /// is compared ([`golden_verdict`]).
    pub adapter: Option<String>,
    /// The WebGPU run's screenshot, beside `shot` (`<stem>-webgpu.png`), and its resized one.
    pub webgpu: PathBuf,
    pub webgpu_resized: PathBuf,
    /// The page's warnings, which do not fail the smoke.
    pub warnings: Vec<String>,
}

/// Plays the built folder `dir` in headless Chromium: waits for the game to start and draw,
/// presses the right arrow, saves a screenshot to `shot` and fails on any console error, page
/// error or panic, on a canvas of one flat colour, or on Chrome's autoplay warning (sound
/// started before a gesture, AUD-19). With `fixture`, the fixture's marker must show the key
/// arrived and the key must have started its sound, and a page served without its package must
/// say so without panicking (IO-16). Nothing is downloaded; the page is served on loopback.
///
/// It also checks the page (PLAT-26): Tab leaves focus on the canvas, the canvas draws at its
/// CSS size times the device pixel ratio, and again after the viewport changes to
/// [`SMOKE_RESIZED`], where it saves a second screenshot beside `shot` and checks it the same
/// way. With `fixture`, a gesture gives the fixture the pointer lock it asked for at start.
///
/// It plays twice (RHI-34): on WebGPU, saving `<stem>-webgpu.png`, then on WebGL2, saving
/// `shot`. Each run's page must name the backend it asked for; a WebGPU run whose page found
/// no WebGPU adapter fails, naming the switch. With `fixture`, each run also sees the page
/// lose its device and recover, and the fixture's validation-error count must be 0 before the
/// loss and after the recovery, and its frame counts must rise from before the loss, to after
/// the recovery, to the frame that drew the key. A screenshot of a WebGPU canvas in
/// headless Chromium may be blank (VER-40 saw blank ones; VER-32's was drawn), so the WebGPU
/// run judges its screenshots only when they are not one flat colour, and otherwise says so
/// (see VER-40).
pub fn smoke(dir: &Path, shot: &Path, fixture: bool) -> Result<Smoke, String> {
    let exe = crate::cdp::find_chromium().ok_or("no Chromium: set CHROME or install one")?;
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|err| format!("could not listen on loopback: {err}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let root = dir.to_path_buf();
    // The server lives as long as the process; the smoke is the last thing `web` does.
    std::thread::spawn(move || listen(&listener, &root, false));
    let stem = shot.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
    let webgpu_shot = shot.with_file_name(format!("{stem}-webgpu.png"));
    let webgpu = smoke_on(&exe, port, dir, &webgpu_shot, fixture, PageGpu::WebGpu)?;
    let gl = smoke_on(&exe, port, dir, shot, fixture, PageGpu::Gl)?;
    let mut warnings = webgpu.warnings;
    warnings.extend(gl.warnings);
    Ok(Smoke {
        shot: gl.shot,
        resized: gl.resized,
        adapter: gl.adapter,
        webgpu: webgpu.shot,
        webgpu_resized: webgpu.resized,
        warnings,
    })
}

/// One smoke run's screenshots and warnings.
struct Run {
    shot: PathBuf,
    resized: PathBuf,
    /// The page's first adapter line (`euc: gpu adapter ...`), if it logged one.
    adapter: Option<String>,
    warnings: Vec<String>,
}

/// One run of [`smoke`] in a new Chromium that draws with `gpu`.
fn smoke_on(
    exe: &Path,
    port: u16,
    dir: &Path,
    shot: &Path,
    fixture: bool,
    gpu: PageGpu,
) -> Result<Run, String> {
    println!(
        "== web smoke ({}): {} in {}",
        gpu.backend(),
        dir.display(),
        exe.display()
    );
    let extra = smoke_extra_switches();
    let mut switches: Vec<&str> = gpu.switches().to_vec();
    switches.extend(extra.iter().map(String::as_str));
    if !extra.is_empty() {
        println!(
            "   extra switches ({SMOKE_SWITCHES_VAR}): {}",
            extra.join(" ")
        );
    }
    let browser = crate::cdp::Browser::launch(exe, SMOKE_WINDOW, &switches)?;
    let mut page = browser.page()?;
    for domain in [
        "Runtime.enable",
        "Log.enable",
        "Page.enable",
        "WebAudio.enable",
    ] {
        page.call(domain, serde_json::json!({}))?;
    }
    // The viewport, whatever the window's chrome leaves (SMOKE_VIEWPORT).
    let (w, h) = SMOKE_VIEWPORT;
    page.call(
        "Emulation.setDeviceMetricsOverride",
        serde_json::json!({ "width": w, "height": h, "deviceScaleFactor": 1, "mobile": false }),
    )?;
    // A headless page is in no focused, front window, and Chromium grants pointer lock only to
    // one ("The root document of this element is not valid for pointer lock").
    page.call(
        "Emulation.setFocusEmulationEnabled",
        serde_json::json!({ "enabled": true }),
    )?;
    page.call("Page.bringToFront", serde_json::json!({}))?;
    page.call(
        "Page.navigate",
        serde_json::json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )?;
    let started = evaluate(&mut page, &wait_script(true));
    let errors = page_errors(&page.events);
    if let Err(err) = started {
        return Err(failure(&format!("the game did not start: {err}"), &errors));
    }
    check_backend(&console_lines(&page.events), gpu)
        .map_err(|err| format!("web smoke failed: {err}"))?;
    // Which adapter drew, for every run's log (VER-40 C1).
    let start_lines = console_lines(&page.events);
    let adapter = adapter_lines(&start_lines)
        .first()
        .map(|line| line.to_string());
    for line in adapter_lines(&start_lines) {
        println!("web smoke ({}): {line}", gpu.backend());
    }
    if fixture {
        // The fixture's page pins its package, fetched whole (IO-24).
        check_pinned(&start_lines)?;
        // And its wasm carries the key that signed it (IO-37).
        check_signed(&start_lines)?;
    }
    if fixture {
        // The fixture loses its device a few frames in; wait for the page to recover and the
        // fixture to count its errors again.
        let mut tries = 0;
        while check_recovery(&console_lines(&page.events)).is_err() && tries < SMOKE_RECOVERY_TRIES
        {
            evaluate(&mut page, &wait_script(false))?;
            tries += 1;
        }
        let lines = console_lines(&page.events);
        let log = save_console(shot, gpu, &lines);
        check_recovery(&lines).map_err(|err| {
            let mut err = format!("web smoke failed ({}): {err}", gpu.backend());
            for line in validation_error_lines(&lines) {
                err.push_str(&format!("\n  {line}"));
            }
            if let Some(log) = &log {
                err.push_str(&format!("\n  the page's console: {}", log.display()));
            }
            failure(&err, &page_errors(&page.events))
        })?;
    }
    for kind in ["keyDown", "keyUp"] {
        page.call(
            "Input.dispatchKeyEvent",
            serde_json::json!({
                "type": kind, "key": "ArrowRight", "code": "ArrowRight",
                "windowsVirtualKeyCode": 39, "nativeVirtualKeyCode": 39
            }),
        )?;
        evaluate(&mut page, &wait_script(false))?;
    }
    // Tab would move focus off the canvas if the page took it.
    for kind in ["keyDown", "keyUp"] {
        page.call(
            "Input.dispatchKeyEvent",
            serde_json::json!({
                "type": kind, "key": "Tab", "code": "Tab",
                "windowsVirtualKeyCode": 9, "nativeVirtualKeyCode": 9
            }),
        )?;
    }
    evaluate(&mut page, &wait_script(false))?;
    let focused = evaluate(
        &mut page,
        "document.activeElement ? document.activeElement.id : ''",
    )?;
    if focused != "euc-canvas" {
        return Err(format!(
            "web smoke failed: Tab moved focus off the canvas (to {focused})"
        ));
    }
    if fixture {
        // The fixture asked for mouse look at start, which the browser refuses; the page asks
        // again at the next gesture (the key press above, or this click).
        let (w, h) = SMOKE_VIEWPORT;
        for kind in ["mousePressed", "mouseReleased"] {
            page.call(
                "Input.dispatchMouseEvent",
                serde_json::json!({
                    "type": kind, "x": w / 2, "y": h / 2, "button": "left", "clickCount": 1
                }),
            )?;
        }
        evaluate(&mut page, &wait_script(false))?;
        let locked = evaluate(
            &mut page,
            "document.pointerLockElement ? document.pointerLockElement.id : ''",
        )?;
        if locked != "euc-canvas" {
            return Err(
                "web smoke failed: no gesture gave the fixture the pointer lock it asked for"
                    .into(),
            );
        }
    }
    if let Some(parent) = shot.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    let (w, h, ratio) = SMOKE_RESIZED;
    let resized = shot.with_file_name(format!(
        "{}-{w}x{h}@{ratio}x.png",
        shot.file_stem().and_then(|s| s.to_str()).unwrap_or("shot")
    ));
    let mut key_check = None;
    if fixture {
        // The page reads the key's frame back on a later frame (VER-40).
        let mut tries = 0;
        while frame_check(&console_lines(&page.events), "key").is_none()
            && tries < SMOKE_CHECK_TRIES
        {
            evaluate(&mut page, &wait_script(false))?;
            tries += 1;
        }
        let lines = console_lines(&page.events);
        let judged = check_frames(&lines).and_then(|()| check_frame_colours(&lines));
        key_check = Some(judged.map_err(|err| {
            failure(
                &format!("web smoke failed ({}): {err}", gpu.backend()),
                &page_errors(&page.events),
            )
        })?);
        // The lines the checks above judged, so the log shows the evidence.
        for line in evidence(&lines) {
            println!("web smoke ({}): {line}", gpu.backend());
        }
    }
    // A screenshot of a WebGPU canvas in headless Chromium may be blank (VER-40), so
    // the WebGPU run judges its pixels only when the shot is not one flat colour; the frame
    // lines above stand in for them meanwhile.
    let pixels = if gpu == PageGpu::Gl {
        Pixels::Judge
    } else {
        Pixels::IfDrawn
    };
    look(&mut page, shot, fixture, pixels, key_check.as_ref())?;
    page.call(
        "Emulation.setDeviceMetricsOverride",
        serde_json::json!({ "width": w, "height": h, "deviceScaleFactor": ratio, "mobile": false }),
    )?;
    evaluate(&mut page, &wait_script(false))?;
    look(&mut page, &resized, fixture, pixels, None)?;
    if gpu == PageGpu::WebGpu && !fixture_drawn(shot) {
        if fixture {
            println!("{WEBGPU_SHOT_NOT_JUDGED}");
        } else {
            println!("{WEBGPU_PIXELS_NOT_JUDGED}");
        }
    }
    check_audio(&page.events, fixture).map_err(|err| format!("web smoke failed: {err}"))?;
    let marks = evaluate(&mut page, FIRST_FRAME_MARKS)?;
    check_first_frame_mark(&marks).map_err(|err| format!("web smoke failed: {err}"))?;
    let loaded = evaluate(
        &mut page,
        r#"performance.getEntriesByType("resource").map((e) => [e.name, e.encodedBodySize, e.decodedBodySize, e.responseStatus])"#,
    )?;
    check_precompressed(dir, &loaded).map_err(|err| format!("web smoke failed: {err}"))?;
    let warnings = page_warnings(&page.events);
    // The missing-package page is the same on either backend: the WebGL2 run checks it, and
    // the package read over HTTP (IO-17).
    if fixture && gpu == PageGpu::Gl {
        missing_package(&mut page, dir, port)?;
        ranged_package(&mut page, dir, port)?;
        wrong_pin(&mut page, dir, port)?;
        wrong_signature(&mut page, dir, port)?;
    }
    Ok(Run {
        shot: shot.to_path_buf(),
        resized,
        adapter,
        warnings,
    })
}

/// How many `euc:first-frame` marks the page holds (VER-52).
const FIRST_FRAME_MARKS: &str = r#"performance.getEntriesByName("euc:first-frame", "mark").length"#;

/// The page set the first-frame mark `xtask web-budget` reads exactly once, however many frames
/// it drew (VER-52).
fn check_first_frame_mark(count: &serde_json::Value) -> Result<(), String> {
    match count.as_u64() {
        Some(1) => Ok(()),
        _ => Err(format!(
            "the page holds {count} `{}` marks, not one: euc_client sets it at its first whole frame \
             and xtask web-budget reads it (VER-52)",
            crate::web_budget::FIRST_FRAME_MARK
        )),
    }
}

/// The page's console lines below warning level (`console.log`, `console.info`), as text.
pub fn console_lines(events: &[serde_json::Value]) -> Vec<String> {
    events
        .iter()
        .filter(|e| e["method"] == "Runtime.consoleAPICalled")
        .filter(|e| matches!(e["params"]["type"].as_str(), Some("log" | "info")))
        .map(|e| {
            e["params"]["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["value"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// Whether `png` is one flat colour (or not a PNG).
pub(crate) fn is_flat(png: &[u8]) -> bool {
    let Ok(image) = image::load_from_memory_with_format(png, image::ImageFormat::Png) else {
        return true;
    };
    let image = image.to_rgb8();
    let first = *image.get_pixel(0, 0);
    image.pixels().all(|p| *p == first)
}

/// Whether the screenshot saved at `shot` shows a drawn frame (not one flat colour).
fn fixture_drawn(shot: &Path) -> bool {
    fs::read(shot).is_ok_and(|png| !is_flat(&png))
}

/// The fixture's line for each validation error, with the error's text (RHI-34).
pub fn validation_error_lines(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.starts_with("euc: validation error:"))
        .collect()
}

/// Saves the page's console beside the screenshot (`<stem>-<backend>-console.log`), so a person's
/// run on real hardware can send it; `None` when it could not be written.
fn save_console(shot: &Path, gpu: PageGpu, lines: &[String]) -> Option<PathBuf> {
    let stem = shot.file_stem()?.to_string_lossy().into_owned();
    let tag = format!("-{}", gpu.backend());
    let name = if stem.ends_with(&tag) {
        format!("{stem}-console.log")
    } else {
        format!("{stem}{tag}-console.log")
    };
    let path = shot.with_file_name(name);
    let mut text = lines.join("\n");
    text.push('\n');
    fs::write(&path, text).ok().map(|()| path)
}

/// The page's lines the smoke judges (backend, loss and recovery, validation counts, frame
/// counts and the key), in the order the page logged them.
pub fn evidence(lines: &[String]) -> Vec<&str> {
    const PREFIXES: &[&str] = &[
        "euc: gpu backend",
        "euc: gpu adapter retry",
        "euc: gpu device recovered",
        "euc: validation errors",
        "euc: frames drawn",
        "euc: the key reached the game",
        "euc: frame check",
    ];
    lines
        .iter()
        .map(|line| line.as_str())
        .filter(|line| PREFIXES.iter().any(|prefix| line.contains(prefix)))
        .collect()
}

/// RHI-34 S1: the fixture's frame counts (`frames drawn` before the loss and after the
/// recovery, then the key's frame) rise from line to line, so frames were drawn on both sides
/// of the loss and the key's frame drew after them.
pub fn check_frames(lines: &[String]) -> Result<(), String> {
    let mut counts = Vec::new();
    let mut key = false;
    let mut frames = 0;
    for line in lines {
        if let Some(n) = line.strip_prefix(FRAMES_LINE) {
            frames += 1;
            counts.push((line.as_str(), n.parse::<u64>().ok()));
        } else if let Some(n) = line
            .strip_prefix(KEY_LINE)
            .and_then(|r| r.strip_suffix(')'))
        {
            key = true;
            counts.push((line.as_str(), n.parse::<u64>().ok()));
        }
    }
    if frames < 2 {
        return Err(format!(
            "the fixture logged its frame count {frames} times, not before the loss and after the recovery"
        ));
    }
    if !key {
        return Err(format!(
            "the key did not reach the game (no \"{KEY_LINE}N)\" line)"
        ));
    }
    let mut last: Option<(&str, u64)> = None;
    for (line, n) in counts {
        let n = n.ok_or_else(|| format!("\"{line}\" has no frame number"))?;
        if let Some((before, m)) = last
            && n <= m
        {
            return Err(format!(
                "no frame was drawn between \"{before}\" and \"{line}\""
            ));
        }
        last = Some((line, n));
    }
    Ok(())
}

/// RHI-34: the page named the backend `gpu` asks for, and no other.
pub fn check_backend(lines: &[String], gpu: PageGpu) -> Result<(), String> {
    let named: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix(BACKEND_LINE))
        .collect();
    match named.as_slice() {
        // VER-40 C1: a WebGPU run's log names the adapter that drew.
        [backend] if *backend == gpu.backend() => {
            let named = adapter_lines(lines)
                .iter()
                .any(|line| !line[ADAPTER_LINE.len()..].trim_start().starts_with('('));
            if gpu == PageGpu::WebGpu && !named {
                return Err(format!(
                    "the page did not name its WebGPU adapter (no \"{ADAPTER_LINE}<name> ...\" line)"
                ));
            }
            Ok(())
        }
        [] => Err(format!(
            "the page did not name its GPU backend (no \"{BACKEND_LINE}...\" line)"
        )),
        [backend] if gpu == PageGpu::WebGpu => Err(format!(
            "the page drew on {backend}, not webgpu: Chromium gave no WebGPU adapter with {}",
            gpu.switch()
        )),
        other => Err(format!(
            "the page named backends {other:?} where it should name only {} (Chromium with {})",
            gpu.backend(),
            gpu.switch()
        )),
    }
}

/// RHI-34: the page recovered from the fixture's device loss, and the fixture counted 0
/// validation errors before the loss and after the recovery.
pub fn check_recovery(lines: &[String]) -> Result<(), String> {
    if !lines.iter().any(|line| line == RECOVERED_LINE) {
        return Err(format!(
            "the page did not log \"{RECOVERED_LINE}\" after the device loss"
        ));
    }
    let counts: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix(VALIDATION_LINE))
        .collect();
    if counts.len() < 2 {
        return Err(format!(
            "the fixture logged its validation errors {} times, not before the loss and after the recovery",
            counts.len()
        ));
    }
    match counts.iter().find(|count| **count != "0") {
        Some(count) => Err(format!(
            "the page logged {count} validation errors: every page must log none"
        )),
        None => Ok(()),
    }
}

/// Checks the page as it is now: the canvas's drawing size, then a screenshot saved to `shot`,
/// the console, and, with `pixels`, the screenshot's pixels, which must also show the colours
/// of the page's own `check` of its frame where they were read (VER-40).
fn look(
    page: &mut crate::cdp::Page,
    shot: &Path,
    fixture: bool,
    pixels: Pixels,
    check: Option<&FrameCheck>,
) -> Result<(), String> {
    let size = evaluate(
        page,
        r#"(() => { const c = document.getElementById("euc-canvas"); const r = c.getBoundingClientRect();
  return [c.width, c.height, r.width, r.height, window.devicePixelRatio, r.left, r.top]; })()"#,
    )?;
    let number = |i: usize| size[i].as_f64().unwrap_or(f64::NAN);
    check_drawing_size(
        [number(0) as u32, number(1) as u32],
        [number(2), number(3)],
        number(4),
    )
    .map_err(|err| format!("web smoke failed: {err}"))?;
    let png = page.call(
        "Page.captureScreenshot",
        serde_json::json!({ "format": "png" }),
    )?;
    let png = base64_decode(png["data"].as_str().unwrap_or_default())
        .ok_or("the screenshot was not base64")?;
    fs::write(shot, &png).map_err(|err| format!("{}: {err}", shot.display()))?;
    let errors = page_errors(&page.events);
    if !errors.is_empty() {
        return Err(failure("the page logged errors", &errors));
    }
    if pixels == Pixels::IfDrawn && is_flat(&png) {
        return Ok(());
    }
    check_shot(&png, fixture).map_err(|err| format!("{err} (screenshot: {})", shot.display()))?;
    if let Some(check) = check {
        let place = ShotPlace {
            drawing: [number(0), number(1)],
            css: [number(5), number(6), number(2), number(3)],
            ratio: number(4),
        };
        check_shot_against(&png, check, place)
            .map_err(|err| format!("web smoke failed: {err} (screenshot: {})", shot.display()))?;
    }
    Ok(())
}

/// One frame check the page logged (VER-40): its label, and each point's name, place in the
/// drawing (window pixels) and colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameCheck {
    pub label: String,
    pub points: Vec<(String, [u32; 2], [u8; 3])>,
}

/// The last frame check labelled `label` in the page's lines: `Some(Err)` when it failed or
/// cannot be read, `None` when the page has not logged it.
pub fn frame_check(lines: &[String], label: &str) -> Option<Result<FrameCheck, String>> {
    lines.iter().rev().find_map(|line| {
        let rest = line.strip_prefix(FRAME_CHECK_LINE)?;
        let (named, points) = rest.split_once(' ').unwrap_or((rest, ""));
        (named == label).then(|| parse_frame_check(label, points))
    })
}

fn parse_frame_check(label: &str, points: &str) -> Result<FrameCheck, String> {
    if let Some(why) = points.strip_prefix("failed: ") {
        return Err(format!("the page's frame check {label} failed: {why}"));
    }
    let unreadable = || format!("the page's frame check {label} cannot be read: {points}");
    let numbers =
        |text: &str| -> Option<Vec<u32>> { text.split(',').map(|n| n.parse().ok()).collect() };
    let mut parsed = Vec::new();
    for point in points.split_whitespace() {
        let (name, rest) = point.split_once('@').ok_or_else(unreadable)?;
        let (at, colour) = rest.split_once('=').ok_or_else(unreadable)?;
        let at = numbers(at)
            .filter(|v| v.len() == 2)
            .ok_or_else(unreadable)?;
        let colour = numbers(colour)
            .filter(|v| v.len() == 3 && v.iter().all(|c| *c <= 255))
            .ok_or_else(|| {
                format!("the page's frame check {label} read no colour at {name}: {point}")
            })?;
        parsed.push((
            name.to_string(),
            [at[0], at[1]],
            [colour[0] as u8, colour[1] as u8, colour[2] as u8],
        ));
    }
    Ok(FrameCheck {
        label: label.to_string(),
        points: parsed,
    })
}

/// Whether `colour` is within `tolerance` of `want` in every channel.
fn near(colour: [u8; 3], want: [u8; 3], tolerance: u8) -> bool {
    colour
        .iter()
        .zip(want)
        .all(|(c, w)| c.abs_diff(w) <= tolerance)
}

/// VER-40: the page's checks of its own frame. After the recovery (`recovered`) the marker is
/// red and each quadrant its colour; on the frame that drew the key (`key`) the marker is green
/// and the quadrants unchanged. Returns the key's check, which the screenshot is held to.
pub fn check_frame_colours(lines: &[String]) -> Result<FrameCheck, String> {
    let quadrants = [("q0", 0), ("q1", 1), ("q2", 2), ("q3", 3)];
    let judge = |label: &str, marker: usize, wrong: &str| -> Result<FrameCheck, String> {
        let check = frame_check(lines, label).ok_or_else(|| {
            format!("the page logged no frame check {label} (\"{FRAME_CHECK_LINE}{label} ...\")")
        })??;
        let want = |name: &str, cell: usize| -> Result<(), String> {
            let (_, at, colour) = check
                .points
                .iter()
                .find(|(n, _, _)| n == name)
                .ok_or_else(|| format!("the frame check {label} has no point {name}"))?;
            let [r, g, b, _] = FIXTURE_COLOURS[cell];
            if near(*colour, [r, g, b], FRAME_CHECK_TOLERANCE) {
                return Ok(());
            }
            let why = if name == "marker" {
                wrong.to_string()
            } else {
                format!("the quadrant {name} is not its colour {:?}", [r, g, b])
            };
            Err(format!(
                "the frame check {label} read {colour:?} at {name} ({}, {}): {why}",
                at[0], at[1]
            ))
        };
        want("marker", marker)?;
        for (name, cell) in quadrants {
            want(name, cell)?;
        }
        Ok(check)
    };
    judge(
        "recovered",
        4,
        "the marker is not red after the recovery, before the key",
    )?;
    judge(
        "key",
        5,
        "the marker is not green on the frame that drew the key",
    )
}

/// Where the canvas is in a screenshot: its drawing size, its CSS box (left, top, width,
/// height) and the device pixel ratio.
#[derive(Clone, Copy, Debug)]
pub struct ShotPlace {
    pub drawing: [f64; 2],
    pub css: [f64; 4],
    pub ratio: f64,
}

impl ShotPlace {
    /// The screenshot pixel showing the drawing's pixel `at`.
    fn pixel(&self, at: [u32; 2]) -> [u32; 2] {
        let [left, top, width, height] = self.css;
        let x = (left + (f64::from(at[0]) + 0.5) * width / self.drawing[0]) * self.ratio;
        let y = (top + (f64::from(at[1]) + 0.5) * height / self.drawing[1]) * self.ratio;
        [x.max(0.0) as u32, y.max(0.0) as u32]
    }
}

/// VER-40: the screenshot shows the colours the page's `check` read, where it read them.
pub fn check_shot_against(png: &[u8], check: &FrameCheck, place: ShotPlace) -> Result<(), String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|err| format!("the screenshot is not a PNG: {err}"))?
        .to_rgb8();
    for (name, at, colour) in &check.points {
        let [x, y] = place.pixel(*at);
        let Some(shown) = image.get_pixel_checked(x, y) else {
            return Err(format!(
                "the frame check {}'s point {name} ({}, {}) is outside the screenshot",
                check.label, at[0], at[1]
            ));
        };
        if !near(shown.0, *colour, SHOT_CHECK_TOLERANCE) {
            return Err(format!(
                "the screenshot shows {:?} at {name} where the page's frame check {} read {colour:?}",
                shown.0, check.label
            ));
        }
    }
    Ok(())
}

/// PKG-24: every file the page loaded that has a precompressed `.gz` beside it in `dir` must have
/// come over the wire compressed (`loaded` is the page's resource entries as `[url, encoded
/// size, decoded size, status]`), so the smoke plays the `.gz` files a web release holds. A range
/// (status 206) is of the file itself, never of a precompressed copy (IO-17): the client reads a
/// package's header that way before it fetches the package whole.
pub fn check_precompressed(dir: &Path, loaded: &serde_json::Value) -> Result<(), String> {
    let mut compressed_wasm = false;
    for entry in loaded.as_array().into_iter().flatten() {
        let url = entry[0].as_str().unwrap_or_default();
        let name = url.split(['?', '#']).next().unwrap_or_default();
        let name = name.rsplit('/').next().unwrap_or_default();
        if name.is_empty() || !dir.join(format!("{name}.gz")).is_file() {
            continue;
        }
        if entry[3].as_u64() == Some(206) {
            continue;
        }
        let (encoded, decoded) = (entry[1].as_u64(), entry[2].as_u64());
        if !matches!((encoded, decoded), (Some(e), Some(d)) if e < d) {
            return Err(format!(
                "{name} has a precompressed file beside it but came over the wire as {} of {} bytes",
                encoded.unwrap_or(0),
                decoded.unwrap_or(0)
            ));
        }
        compressed_wasm |= name.ends_with(".wasm");
    }
    // A web release's wasm always has one; the page must have loaded it.
    let release_wasm = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().ends_with(".wasm.gz"));
    if release_wasm && !compressed_wasm {
        return Err("the page loaded no wasm that has a precompressed file beside it".into());
    }
    Ok(())
}

/// Fails unless a canvas of `drawing` pixels draws at its `css` size times `ratio` (PLAT-26), to
/// a pixel: a browser measures the canvas in whole device pixels.
pub fn check_drawing_size(drawing: [u32; 2], css: [f64; 2], ratio: f64) -> Result<(), String> {
    let want = css.map(|side| side * ratio);
    let off = |i: usize| (f64::from(drawing[i]) - want[i]).abs() > 1.0;
    if !ratio.is_finite() || want.iter().any(|w| !w.is_finite()) || off(0) || off(1) {
        return Err(format!(
            "the canvas draws at {}x{} but its CSS size {}x{} at ratio {ratio} is {}x{}",
            drawing[0], drawing[1], css[0], css[1], want[0], want[1]
        ));
    }
    Ok(())
}

/// IO-16: the fixture's page and module served from a folder with no `content.mpak` must say so
/// on the page's loading line and in the console, and must not panic.
fn missing_package(page: &mut crate::cdp::Page, dir: &Path, port: u16) -> Result<(), String> {
    let missing = dir.join("missing");
    fs::create_dir_all(&missing).map_err(|err| format!("{}: {err}", missing.display()))?;
    // Every file but the package, whose name a web release hashes (PKG-24).
    let mut package = PACKAGE.to_string();
    let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if name.contains(".mpak") {
            if name.ends_with(".mpak") {
                package = name;
            }
            continue;
        }
        fs::copy(entry.path(), missing.join(&name))
            .map_err(|err| format!("{}: {err}", entry.path().display()))?;
    }
    println!("== web smoke: a page without its package");
    let seen = page.events.len();
    let line = page
        .call(
            "Page.navigate",
            serde_json::json!({ "url": format!("http://127.0.0.1:{port}/missing/") }),
        )
        .and_then(|_| evaluate(page, &failure_script()));
    let _ = fs::remove_dir_all(&missing);
    let line =
        line.map_err(|err| format!("web smoke failed: a page without its package: {err}"))?;
    check_missing_package(
        line.as_str().unwrap_or_default(),
        &page_errors(&page.events[seen..]),
        &package,
    )
}

/// The fixture plays its package in range chunks over HTTP (IO-17): with its start content, the
/// page fetches the cells and what they need, not the filler, before the game starts; without
/// (`?start-content=none`), the cook's start set when the package names one (IO-20), else the
/// whole package.
fn ranged_package(page: &mut crate::cdp::Page, dir: &Path, port: u16) -> Result<(), String> {
    let ranged = dir.join("ranged");
    fs::create_dir_all(&ranged).map_err(|err| format!("{}: {err}", ranged.display()))?;
    let mut package = PACKAGE.to_string();
    let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if name.contains(".mpak") {
            if name.ends_with(".mpak") {
                package = name;
            }
            continue;
        }
        fs::copy(entry.path(), ranged.join(&name))
            .map_err(|err| format!("{}: {err}", entry.path().display()))?;
    }
    let result = (|| -> Result<(), String> {
        // Named start content wins over the cook's start set; without either the whole
        // package comes in (IO-20).
        for (query, start, whole, what) in [
            ("", true, false, "with start content"),
            (
                "?start-content=none",
                true,
                false,
                "with the cook's start set",
            ),
            ("?start-content=none", false, true, "without start content"),
        ] {
            let bytes = fixture_ranged_package(start)?;
            let header = euc_io::package::PackageHeader::read(
                &bytes[..euc_io::package::HEADER_SIZE as usize],
            )
            .map_err(|err| err.to_string())?;
            let data = bytes.len() as u64 - header.data_off;
            let bytes = FixtureKey::trusted().write_signed(&ranged.join(&package), &bytes)?;
            // The page pins the package it is served (IO-24).
            repin_page(&ranged, &package, &bytes, false)?;
            {
                println!("== web smoke: a package over HTTP {what}");
                let seen = page.events.len();
                page.call(
                    "Page.navigate",
                    serde_json::json!({ "url": format!("http://127.0.0.1:{port}/ranged/{query}") }),
                )?;
                evaluate(page, &wait_script(true)).map_err(|err| {
                    failure(
                        &format!("a package over HTTP {what} did not start: {err}"),
                        &page_errors(&page.events[seen..]),
                    )
                })?;
                let lines = console_lines(&page.events[seen..]);
                check_pinned(&lines).map_err(|err| format!("{what}: {err}"))?;
                check_signed(&lines).map_err(|err| format!("{what}: {err}"))?;
                let fetched = start_set_bytes(&lines)?;
                check_start_set(fetched, data, whole).map_err(|err| {
                    failure(
                        &format!("{what}: {err}"),
                        &page_errors(&page.events[seen..]),
                    )
                })?;
                println!("web smoke: {what}, {fetched} of {data} bytes in before the start");
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&ranged);
    result
}

/// Writes the page in `folder` pinning `package` to the digest of `bytes` (IO-24), or, with
/// `wrong`, to another digest; the page's precompressed copies are removed, so the server sends
/// the page written.
fn repin_page(folder: &Path, package: &str, bytes: &[u8], wrong: bool) -> Result<String, String> {
    let mut digest =
        euc_io::PackageReader::from_bytes(package, bytes.to_vec(), euc_io::VerifyMode::Never)
            .and_then(|reader| reader.digest())
            .map_err(|err| format!("web smoke: {err}"))?;
    if wrong {
        digest.0[0] ^= 0xff;
    }
    let index = folder.join("index.html");
    let page = fs::read_to_string(&index).map_err(|err| format!("{}: {err}", index.display()))?;
    fs::write(
        &index,
        with_digests_meta(&page, &[(package.to_string(), digest)]),
    )
    .map_err(|err| format!("{}: {err}", index.display()))?;
    for suffix in [".br", ".gz"] {
        let _ = fs::remove_file(folder.join(format!("index.html{suffix}")));
    }
    Ok(digest.to_hex())
}

/// The page logged that its package is the pinned one (IO-24).
fn check_pinned(lines: &[String]) -> Result<(), String> {
    if lines
        .iter()
        .any(|line| line.starts_with("euc: content pinned "))
    {
        Ok(())
    } else {
        Err("web smoke failed: the page did not say its package is the pinned one (`euc: content pinned`)".into())
    }
}

/// IO-24: a page that pins another digest than its package's must stop loading with the
/// `WrongPackage` text on its loading line and in the console, on the whole-fetch route (the
/// fixture's own package) and the ranged one (the package in range chunks), with nothing else
/// loaded and nothing panicking.
fn wrong_pin(page: &mut crate::cdp::Page, dir: &Path, port: u16) -> Result<(), String> {
    let wrong = dir.join("wrong-pin");
    fs::create_dir_all(&wrong).map_err(|err| format!("{}: {err}", wrong.display()))?;
    let mut package = PACKAGE.to_string();
    let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if name.contains(".mpak") {
            if name.ends_with(".mpak") {
                package = name;
            }
            continue;
        }
        fs::copy(entry.path(), wrong.join(&name))
            .map_err(|err| format!("{}: {err}", entry.path().display()))?;
    }
    let result = (|| -> Result<(), String> {
        let whole = fs::read(dir.join(&package)).map_err(|err| format!("{package}: {err}"))?;
        for (bytes, what) in [
            (whole, "fetched whole"),
            (fixture_ranged_package(true)?, "over HTTP"),
        ] {
            // Signed with the fixture's key, so only the pin is wrong.
            let bytes = FixtureKey::trusted().write_signed(&wrong.join(&package), &bytes)?;
            let pinned = repin_page(&wrong, &package, &bytes, true)?;
            println!("== web smoke: a page that pins another package, {what}");
            let seen = page.events.len();
            let line = page
                .call(
                    "Page.navigate",
                    serde_json::json!({ "url": format!("http://127.0.0.1:{port}/wrong-pin/") }),
                )
                .and_then(|_| evaluate(page, &failure_script()))
                .map_err(|err| format!("web smoke failed: a wrong pin {what}: {err}"))?;
            check_wrong_pin(
                line.as_str().unwrap_or_default(),
                &page_errors(&page.events[seen..]),
                &console_lines(&page.events[seen..]),
                &pinned,
            )
            .map_err(|err| format!("{err} ({what})"))?;
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&wrong);
    result
}

/// A wrong pin's loading line and console errors both carry the `WrongPackage` text and the
/// digest the page pinned; nothing past the tables loaded and nothing panicked.
fn check_wrong_pin(
    line: &str,
    errors: &[String],
    lines: &[String],
    pinned: &str,
) -> Result<(), String> {
    let says = |text: &str| {
        text.contains("is not the package this build expects") && text.contains(pinned)
    };
    if !says(line) {
        return Err(format!(
            "web smoke failed: with a wrong pin the page says {line:?}, not that the package is not the one it pins"
        ));
    }
    if !errors
        .iter()
        .any(|error| error.starts_with("console:") && says(error))
    {
        return Err(failure(
            "with a wrong pin the console did not say so",
            errors,
        ));
    }
    if let Some(loaded) = lines.iter().find(|line| {
        line.starts_with("euc: content start set in") || line.starts_with("euc: content pinned")
    }) {
        return Err(format!(
            "web smoke failed: with a wrong pin the page still loaded: {loaded}"
        ));
    }
    let panics: Vec<String> = errors
        .iter()
        .filter(|error| error.contains("panicked") || error.contains("RuntimeError"))
        .cloned()
        .collect();
    if !panics.is_empty() {
        return Err(failure("a wrong pin panicked", &panics));
    }
    Ok(())
}

/// The page logged that its package is signed with the fixture's key (IO-37).
fn check_signed(lines: &[String]) -> Result<(), String> {
    let signed = format!("euc: content signed by {} ", FixtureKey::trusted().id());
    if lines.iter().any(|line| line.starts_with(&signed)) {
        Ok(())
    } else {
        Err(format!(
            "web smoke failed: the page did not say its package is signed with the fixture's key (`{}`)",
            signed.trim_end()
        ))
    }
}

/// IO-37: the fixture's package unsigned, and signed with another key, must stop the page with
/// the `Untrusted` text on both routes. The page pins each to its own digest, which leaves the
/// signature out, so it is the signature check alone that refuses it.
fn wrong_signature(page: &mut crate::cdp::Page, dir: &Path, port: u16) -> Result<(), String> {
    const FOLDER: &str = "wrong-signature";
    let folder = dir.join(FOLDER);
    fs::create_dir_all(&folder).map_err(|err| format!("{}: {err}", folder.display()))?;
    let result = (|| -> Result<(), String> {
        let mut package = PACKAGE.to_string();
        let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".mpak") {
                package = name;
            } else if !name.contains(".mpak") && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                fs::copy(entry.path(), folder.join(&name))
                    .map_err(|err| format!("{}: {err}", entry.path().display()))?;
            }
        }
        let other = FixtureKey::new("another web smoke fixture");
        for (bytes, route) in [
            (fixture_package()?, "fetched whole"),
            (fixture_ranged_package(true)?, "over HTTP"),
        ] {
            for (signer, what, fault) in [
                (None, "an unsigned package", "the package is not signed"),
                (
                    Some(&other),
                    "a package signed with another key",
                    "its signature does not match",
                ),
            ] {
                println!("== web smoke: {what}, {route}");
                let at = folder.join(&package);
                let served = match signer {
                    Some(key) => key.write_signed(&at, &bytes)?,
                    None => {
                        fs::write(&at, &bytes).map_err(|err| format!("{}: {err}", at.display()))?;
                        bytes.clone()
                    }
                };
                repin_page(&folder, &package, &served, false)?;
                let seen = page.events.len();
                let line = page
                    .call(
                        "Page.navigate",
                        serde_json::json!({ "url": format!("http://127.0.0.1:{port}/{FOLDER}/") }),
                    )
                    .and_then(|_| evaluate(page, &failure_script()))
                    .map_err(|err| format!("web smoke failed: {what} {route}: {err}"))?;
                check_wrong_signature(
                    line.as_str().unwrap_or_default(),
                    &page_errors(&page.events[seen..]),
                    &console_lines(&page.events[seen..]),
                    fault,
                )
                .map_err(|err| format!("{err} ({what}, {route})"))?;
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&folder);
    result
}

/// A refused signature's loading line and console errors both carry the `Untrusted` text with the
/// fixture's key and `fault`; nothing past the tables loaded and nothing panicked.
fn check_wrong_signature(
    line: &str,
    errors: &[String],
    lines: &[String],
    fault: &str,
) -> Result<(), String> {
    let text = format!(
        "is not signed with this game's content key {}: {fault}",
        FixtureKey::trusted().id()
    );
    if !line.contains(&text) {
        return Err(format!(
            "web smoke failed: with a wrong signature the page says {line:?}, not that its package {text}"
        ));
    }
    if !errors
        .iter()
        .any(|error| error.starts_with("console:") && error.contains(&text))
    {
        return Err(failure(
            "with a wrong signature the console did not say so",
            errors,
        ));
    }
    if let Some(loaded) = lines.iter().find(|line| {
        ["start set in", "pinned", "signed by"]
            .iter()
            .any(|what| line.starts_with(&format!("euc: content {what}")))
    }) {
        return Err(format!(
            "web smoke failed: with a wrong signature the page still loaded: {loaded}"
        ));
    }
    let panics: Vec<String> = errors
        .iter()
        .filter(|error| error.contains("panicked") || error.contains("RuntimeError"))
        .cloned()
        .collect();
    if !panics.is_empty() {
        return Err(failure("a wrong signature panicked", &panics));
    }
    Ok(())
}

/// The bytes the page's start set held, from its `euc: content start set in, X of N bytes`.
fn start_set_bytes(lines: &[String]) -> Result<u64, String> {
    lines
        .iter()
        .find_map(|line| {
            line.split("euc: content start set in, ")
                .nth(1)?
                .split(' ')
                .next()?
                .parse()
                .ok()
        })
        .ok_or_else(|| "web smoke failed: the page read no package over HTTP".to_string())
}

/// Without start content the whole of the `data` bytes came in before the start; with it, some
/// but not the filler's chunks.
fn check_start_set(fetched: u64, data: u64, whole: bool) -> Result<(), String> {
    if whole && fetched != data {
        return Err(format!(
            "{fetched} of {data} bytes came in before the start, not all of them"
        ));
    }
    if !whole && (fetched == 0 || fetched + FIXTURE_FILLER_LEN as u64 > data) {
        return Err(format!(
            "{fetched} of {data} bytes came in before the start: the filler should have stayed out"
        ));
    }
    Ok(())
}

/// A promise that resolves with the loading line once it says the game could not start, and
/// rejects when the game starts instead or after the start limit.
fn failure_script() -> String {
    format!(
        r#"new Promise((ok, fail) => {{
  const begun = performance.now();
  const step = () => {{
    const status = document.getElementById("euc-status");
    if (!status) return fail("the game started without its package");
    if (status.textContent.startsWith("The game could not start")) return ok(status.textContent);
    if (performance.now() - begun > {SMOKE_START_MS}) return fail("no error within {SMOKE_START_MS} ms: " + status.textContent);
    requestAnimationFrame(step);
  }};
  requestAnimationFrame(step);
}})"#
    )
}

/// A missing package's loading line and console errors: both name the package the page fetches
/// and the HTTP status, and nothing panicked.
fn check_missing_package(line: &str, errors: &[String], package: &str) -> Result<(), String> {
    let says = |text: &str| text.contains(package) && text.contains("404");
    if !says(line) {
        return Err(format!(
            "web smoke failed: without its package the page says {line:?}, not that {package} was not found"
        ));
    }
    if !errors
        .iter()
        .any(|error| error.starts_with("console:") && says(error))
    {
        return Err(failure(
            "without its package the console did not say so",
            errors,
        ));
    }
    let panics: Vec<String> = errors
        .iter()
        .filter(|error| error.contains("panicked") || error.contains("RuntimeError"))
        .cloned()
        .collect();
    if !panics.is_empty() {
        return Err(failure("a missing package panicked", &panics));
    }
    Ok(())
}

fn failure(what: &str, errors: &[String]) -> String {
    let mut text = format!("web smoke failed: {what}");
    for error in errors {
        text.push_str("\n  ");
        text.push_str(error);
    }
    text
}

/// Runs `script` in the page, waiting for its promise, and returns its value or its rejection.
pub(crate) fn evaluate(
    page: &mut crate::cdp::Page,
    script: &str,
) -> Result<serde_json::Value, String> {
    let result = page.call(
        "Runtime.evaluate",
        serde_json::json!({ "expression": script, "awaitPromise": true, "returnByValue": true }),
    )?;
    if let Some(details) = result.get("exceptionDetails") {
        let exception = &details["exception"];
        let why = exception["value"]
            .as_str()
            .or_else(|| exception["description"].as_str())
            .or_else(|| details["text"].as_str())
            .unwrap_or("the page threw");
        return Err(why.to_string());
    }
    Ok(result["result"]["value"].clone())
}

/// A promise that resolves after the smoke's frames. With `start`, the frames count only once
/// the page's loading line is gone (the game started), and it rejects with the page's error
/// line or after the start limit.
fn wait_script(start: bool) -> String {
    format!(
        r#"new Promise((ok, fail) => {{
  const begun = performance.now();
  let frames = 0;
  const step = () => {{
    const status = {start} ? document.getElementById("euc-status") : null;
    if (status && status.textContent.startsWith("The game could not start")) return fail(status.textContent);
    if (!status) frames += 1;
    if (frames >= {SMOKE_FRAMES}) return ok(frames);
    if (performance.now() - begun > {SMOKE_START_MS}) return fail("no frame within {SMOKE_START_MS} ms");
    requestAnimationFrame(step);
  }};
  requestAnimationFrame(step);
}})"#
    )
}

/// The console errors, page errors and error log entries among DevTools events, as text. A
/// panic reaches the console as an error (`euc_client`'s panic hook), so it is one of these.
pub fn page_errors(events: &[serde_json::Value]) -> Vec<String> {
    events.iter().filter_map(|e| event_text(e, true)).collect()
}

fn page_warnings(events: &[serde_json::Value]) -> Vec<String> {
    events.iter().filter_map(|e| event_text(e, false)).collect()
}

fn event_text(event: &serde_json::Value, errors: bool) -> Option<String> {
    let params = &event["params"];
    let (level, text) = match event["method"].as_str()? {
        "Runtime.consoleAPICalled" => {
            let level = match params["type"].as_str()? {
                "error" | "assert" => "error",
                "warning" => "warning",
                _ => return None,
            };
            let text: Vec<String> = params["args"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    a["value"]
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| a["description"].as_str().map(str::to_string))
                        .unwrap_or_else(|| a["value"].to_string())
                })
                .collect();
            (level, format!("console: {}", text.join(" ")))
        }
        "Runtime.exceptionThrown" => {
            let details = &params["exceptionDetails"];
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("an uncaught exception");
            ("error", format!("uncaught: {text}"))
        }
        "Log.entryAdded" => {
            let entry = &params["entry"];
            let level = match entry["level"].as_str()? {
                "error" => "error",
                "warning" => "warning",
                _ => return None,
            };
            let url = entry["url"].as_str().unwrap_or_default();
            (
                level,
                format!("log: {} {url}", entry["text"].as_str().unwrap_or_default()),
            )
        }
        _ => return None,
    };
    ((level == "error") == errors).then_some(text)
}

/// What Chrome logs when a page makes or resumes an audio context before the player's first
/// gesture.
const AUTOPLAY_WARNING: &str = "AudioContext was not allowed to start";

/// Fails on Chrome's autoplay warning, and for the fixture, whose sound opens on the key the
/// smoke presses, unless one of the page's audio contexts (DevTools' `WebAudio` domain) is
/// running at the end.
pub fn check_audio(events: &[serde_json::Value], fixture: bool) -> Result<(), String> {
    if let Some(warning) = page_warnings(events)
        .into_iter()
        .find(|w| w.contains(AUTOPLAY_WARNING))
    {
        return Err(format!(
            "the page started sound before a gesture: {warning}"
        ));
    }
    if !fixture {
        return Ok(());
    }
    let mut contexts = std::collections::BTreeMap::new();
    for event in events {
        let params = &event["params"];
        match event["method"].as_str() {
            Some("WebAudio.contextCreated" | "WebAudio.contextChanged") => {
                let context = &params["context"];
                if let (Some(id), Some(state)) = (
                    context["contextId"].as_str(),
                    context["contextState"].as_str(),
                ) {
                    contexts.insert(id.to_string(), state.to_string());
                }
            }
            Some("WebAudio.contextWillBeDestroyed") => {
                if let Some(id) = params["contextId"].as_str() {
                    contexts.remove(id);
                }
            }
            _ => {}
        }
    }
    if contexts.values().any(|state| state == "running") {
        return Ok(());
    }
    let states: Vec<&str> = contexts.values().map(String::as_str).collect();
    Err(format!(
        "the fixture's sound is not running after the key press (audio contexts: {states:?})"
    ))
}

/// Fails when the screenshot is one flat colour, and for the fixture when its marker (the middle
/// of the page) is not the green the right arrow turns it.
pub fn check_shot(png: &[u8], fixture: bool) -> Result<(), String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|err| format!("the screenshot is not a PNG: {err}"))?
        .to_rgb8();
    let first = image.get_pixel(0, 0);
    if image.pixels().all(|p| p == first) {
        return Err(format!(
            "the page is one flat colour {:?}: the game drew nothing",
            first.0
        ));
    }
    if fixture {
        let [r, g, b] = image.get_pixel(image.width() / 2, image.height() / 2).0;
        match (r, g, b) {
            (0..=60, 200..=255, 0..=60) => {}
            (200..=255, 0..=60, 0..=60) => {
                return Err(
                    "the fixture's marker is still red: the key did not reach the game".into(),
                );
            }
            _ => {
                return Err(format!(
                    "the middle of the page is {:?}, not the fixture's marker: the canvas is not where the fixture draws it",
                    [r, g, b]
                ));
            }
        }
    }
    Ok(())
}

/// Standard base64 with padding, as DevTools sends screenshots.
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bytes: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut n = 0u32;
        for &c in &chunk[..4 - pad] {
            n = (n << 6) | u32::from(value(c)?);
        }
        n <<= 6 * pad as u32;
        let decoded = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&decoded[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_clang_names_the_install_line_for_each_os() {
        assert_eq!(
            super::clang_hint("clang", super::CcState::Ready, "windows"),
            None
        );
        let windows = super::clang_hint("clang", super::CcState::Missing, "windows").unwrap();
        assert!(windows.starts_with("no `clang` on PATH"), "{windows}");
        assert!(windows.contains("winget install LLVM.LLVM"), "{windows}");
        assert!(
            windows.contains("C:\\Program Files\\LLVM\\bin"),
            "{windows}"
        );
        let mac = super::clang_hint("clang", super::CcState::NoWasm, "macos").unwrap();
        assert!(mac.starts_with("`clang` has no wasm32 target"), "{mac}");
        assert!(mac.contains("brew install llvm"), "{mac}");
        let linux = super::clang_hint("clang-19", super::CcState::Missing, "linux").unwrap();
        assert!(linux.contains("no `clang-19` on PATH"), "{linux}");
        assert!(linux.contains("apt-get install clang"), "{linux}");
    }

    use super::*;
    use std::io::Read;

    #[test]
    fn the_page_holds_the_canvas_and_imports_the_module() {
        let page = page("Walker <2D>");
        assert!(page.contains(r#"<canvas id="euc-canvas""#), "{page}");
        assert!(page.contains(r#"import init from "./game.js";"#), "{page}");
        assert!(page.contains("<title>Walker &lt;2D&gt;</title>"), "{page}");
        assert!(page.contains("Loading Walker &lt;2D&gt;..."), "{page}");
        // A finger on the canvas reaches the game; the page does not scroll or zoom (PLAT-37).
        assert!(page.contains("touch-action: none"), "{page}");
        // UI-23: nor does the rest of the page: no pinch or double-tap zoom, no pull to refresh,
        // no long-press selection, callout or menu off the canvas.
        assert!(page.contains("user-scalable=no"), "{page}");
        assert!(page.contains("maximum-scale=1"), "{page}");
        assert!(page.contains("html, body {"), "{page}");
        for rule in [
            "overscroll-behavior: none",
            "user-select: none",
            "-webkit-touch-callout: none",
        ] {
            assert!(page.contains(rule), "{rule}: {page}");
        }
        assert!(page.matches("touch-action: none").count() >= 2, "{page}");
        assert!(page.contains(r#"addEventListener("contextmenu""#), "{page}");
        assert!(page.contains("e.target !== canvas"), "{page}");
        assert!(
            page.contains(r#"addEventListener("gesturestart""#),
            "{page}"
        );
        // The client takes the loading line down once the game has started (IO-16).
        assert!(!page.contains("remove()"), "{page}");
        // Nothing from outside the folder.
        assert!(!page.contains("http"), "{page}");
        assert!(!page.contains("src="), "{page}");
    }

    #[test]
    fn the_page_names_the_gateway_and_its_hashes_when_asked() {
        assert!(!page("g").contains("euc-gateway"));
        let hashes = vec!["ab".repeat(32), "CD".repeat(32)];
        let page = page_with("g", Some(("https://127.0.0.1:4433/play", &hashes)));
        assert!(
            page.contains(r#"<meta name="euc-gateway" content="https://127.0.0.1:4433/play">"#),
            "{page}"
        );
        let both = format!("{},{}", hashes[0], hashes[1]);
        assert!(
            page.contains(&format!(
                r#"<meta name="euc-gateway-cert-hashes" content="{both}">"#
            )),
            "{page}"
        );
        let page = page_with("g", Some(("https://gw.test", &[])));
        assert!(page.contains("euc-gateway"), "{page}");
        assert!(!page.contains("cert-hashes"), "{page}");
    }

    #[test]
    fn a_request_head_past_the_cap_is_refused() {
        let ok = b"GET /index.html HTTP/1.1\r\nHost: x\r\nAccept-Encoding: br, gzip\r\nRange: bytes=0-9\r\n\r\n";
        let head = read_head(&ok[..]).unwrap().unwrap();
        assert_eq!(head.request.trim(), "GET /index.html HTTP/1.1");
        assert_eq!(head.accepts, "br, gzip");
        assert_eq!(head.range.as_deref(), Some("bytes=0-9"));
        // One long header, then many short ones: each passes the cap before the blank line.
        let mut long = b"GET / HTTP/1.1\r\nX: ".to_vec();
        long.extend(std::iter::repeat_n(b'a', HEAD_CAP as usize));
        long.extend(b"\r\n\r\n");
        assert_eq!(read_head(&long[..]).unwrap(), None);
        let mut many = b"GET / HTTP/1.1\r\n".to_vec();
        while many.len() as u64 <= HEAD_CAP {
            many.extend(b"X-Pad: 0123456789\r\n");
        }
        many.extend(b"\r\n");
        assert_eq!(read_head(&many[..]).unwrap(), None);
        // A head just under the cap is read.
        let mut under = b"GET / HTTP/1.1\r\nX: ".to_vec();
        under.extend(std::iter::repeat_n(b'a', HEAD_CAP as usize - 64));
        under.extend(b"\r\n\r\n");
        assert!(read_head(&under[..]).unwrap().is_some());
    }

    #[test]
    fn the_listen_and_features_flags_are_read() {
        let parse = |extra: &[&str]| {
            let mut all: Vec<String> = ["--manifest-path", "g/Cargo.toml", "--out", "o"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            all.extend(extra.iter().map(|s| s.to_string()));
            Args::parse(all)
        };
        let plain = parse(&["--serve"]).unwrap();
        assert_eq!(plain.listen, None, "loopback unless asked");
        let wide = parse(&[
            "--serve",
            "8080",
            "--listen",
            "0.0.0.0",
            "--features",
            "a,b",
        ])
        .unwrap();
        assert!(!wide.no_default_features);
        assert!(
            parse(&["--no-default-features"])
                .unwrap()
                .no_default_features
        );
        assert_eq!(wide.serve, Some(8080));
        assert_eq!(wide.listen, Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert_eq!(wide.features, ["a", "b"]);
        let err = parse(&["--serve", "--listen", "phone"]).unwrap_err();
        assert!(err.contains("IP address"), "{err}");
        let err = parse(&["--listen", "0.0.0.0"]).unwrap_err();
        assert!(err.contains("mode of --serve"), "{err}");
    }

    #[test]
    fn the_gateway_flags_are_checked() {
        let base = ["--manifest-path", "g/Cargo.toml", "--out", "o"];
        let parse = |extra: &[&str]| {
            let mut all: Vec<String> = base.iter().map(|s| s.to_string()).collect();
            all.extend(extra.iter().map(|s| s.to_string()));
            Args::parse(all)
        };
        let hash = "ab".repeat(32);
        let ok = parse(&[
            "--gateway",
            "https://gw.test:4433",
            "--gateway-cert-hash",
            &hash,
        ])
        .unwrap();
        assert_eq!(ok.gateway.as_deref(), Some("https://gw.test:4433"));
        assert_eq!(ok.gateway_cert_hashes, vec![hash.clone()]);
        let err = parse(&["--gateway", "http://gw.test"]).unwrap_err();
        assert!(err.contains("https"), "{err}");
        let err = parse(&["--gateway-cert-hash", &hash]).unwrap_err();
        assert!(err.contains("needs --gateway"), "{err}");
        let err =
            parse(&["--gateway", "https://gw.test", "--gateway-cert-hash", "abc"]).unwrap_err();
        assert!(err.contains("64 hex digits"), "{err}");
        let err = parse(&[
            "--gateway",
            "https://gw.test",
            "--gateway-cert-hash",
            &hash,
            "--package",
            "rel",
        ])
        .unwrap_err();
        assert!(err.contains("web PKI"), "{err}");
        assert!(parse(&["--gateway", "https://gw.test", "--package", "rel"]).is_ok());
    }

    #[test]
    fn the_drawing_size_check_takes_the_css_size_times_the_ratio() {
        assert!(check_drawing_size([960, 540], [960.0, 540.0], 1.0).is_ok());
        assert!(check_drawing_size([1280, 960], [640.0, 480.0], 2.0).is_ok());
        // The browser snaps a fractional box to device pixels.
        assert!(check_drawing_size([1201, 675], [960.4, 540.0], 1.25).is_ok());
        // Drawn at the CSS size on a ratio-2 screen: blurry, and caught.
        let err = check_drawing_size([640, 480], [640.0, 480.0], 2.0).unwrap_err();
        assert!(err.contains("640x480") && err.contains("1280x960"), "{err}");
        assert!(check_drawing_size([300, 150], [640.0, 480.0], 1.0).is_err());
        assert!(check_drawing_size([1, 1], [f64::NAN, 1.0], 1.0).is_err());
    }

    #[test]
    fn a_wasm_bindgen_version_mismatch_names_the_install_line() {
        let line = "cargo install wasm-bindgen-cli --version 0.2.130 --locked";
        let err = check_wasm_bindgen("0.2.130", Some("wasm-bindgen 0.2.99\n")).unwrap_err();
        assert!(err.contains("0.2.99") && err.contains(line), "{err}");
        let err = check_wasm_bindgen("0.2.130", None).unwrap_err();
        assert!(err.contains("not installed") && err.contains(line), "{err}");
        assert!(check_wasm_bindgen("0.2.130", Some("wasm-bindgen 0.2.130\n")).is_ok());
    }

    #[test]
    fn the_lock_names_the_wasm_bindgen_version() {
        let lock = "[[package]]\nname = \"wasm-bindgen-macro\"\nversion = \"0.2.1\"\n\n\
                    [[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n";
        assert_eq!(wasm_bindgen_version(lock).as_deref(), Some("0.2.130"));
        assert_eq!(
            wasm_bindgen_version("[[package]]\nname = \"serde\"\n"),
            None
        );
        let engine =
            fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.lock"))
                .unwrap();
        assert!(
            wasm_bindgen_version(&engine).is_some(),
            "the engine's lock pins wasm-bindgen"
        );
    }

    #[test]
    fn the_arguments_parse() {
        let args = |s: &str| Args::parse(s.split_whitespace().map(String::from).collect());
        let parsed = args("--manifest-path g/Cargo.toml --out web --serve").unwrap();
        assert_eq!(parsed.manifest_path, PathBuf::from("g/Cargo.toml"));
        assert_eq!(parsed.out, PathBuf::from("web"));
        assert_eq!(parsed.serve, Some(DEFAULT_PORT));
        let parsed =
            args("--manifest-path g/Cargo.toml --out web --serve 9000 --bin walk").unwrap();
        assert_eq!(parsed.serve, Some(9000));
        assert_eq!(parsed.bin.as_deref(), Some("walk"));
        assert!(args("--out web").is_err());
        assert!(args("--manifest-path g/Cargo.toml --out web --serve nine").is_err());
        assert!(args("--manifest-path g/Cargo.toml --out web --upload").is_err());
        let parsed =
            args("--manifest-path g/Cargo.toml --out web --content a.mpak --content-etc2 b.mpak")
                .unwrap();
        assert_eq!(parsed.content_etc2, Some(PathBuf::from("b.mpak")));
    }

    /// VER-55: `--no-browser` is a mode of `--smoke`, for the fixture or a named game, with or
    /// without `--package`, and takes no screenshot.
    #[test]
    fn the_no_browser_smoke_parses() {
        let args = |s: &str| Args::parse(s.split_whitespace().map(String::from).collect());
        let parsed = args("--smoke --no-browser --package").unwrap();
        assert!(parsed.fixture && parsed.no_browser && parsed.package.is_some());
        let parsed = args("--manifest-path g/Cargo.toml --out web --smoke --no-browser").unwrap();
        assert!(!parsed.fixture && parsed.no_browser);
        assert!(args("--manifest-path g/Cargo.toml --out web --no-browser")
            .unwrap_err()
            .contains("mode of --smoke"));
        assert!(args("--smoke shot.png --no-browser")
            .unwrap_err()
            .contains("no screenshot"));
    }

    /// MCP-34: starter-check's web build runs in its target folder and never prompts.
    #[test]
    fn every_cargo_command_takes_the_callers_variables() {
        let env = vec![
            ("CARGO_TARGET_DIR".to_string(), OsString::from("/t")),
            ("GIT_TERMINAL_PROMPT".to_string(), OsString::from("0")),
        ];
        let command = cargo_command(&env);
        let envs: Vec<(String, Option<OsString>)> = command
            .get_envs()
            .map(|(key, value)| (key.to_string_lossy().into_owned(), value.map(Into::into)))
            .collect();
        for (key, value) in &env {
            assert!(
                envs.iter()
                    .any(|(k, v)| k == key && v.as_ref() == Some(value)),
                "{key}: {envs:?}"
            );
        }
        assert!(cargo_command(&[]).get_envs().next().is_none());
    }

    #[test]
    fn a_bare_smoke_plays_the_fixture() {
        let args = |s: &str| Args::parse(s.split_whitespace().map(String::from).collect());
        let mut parsed = args("--smoke").unwrap();
        assert!(parsed.fixture);
        parsed.resolve(Path::new("engine"), Path::new("target"));
        assert_eq!(parsed.manifest_path, Path::new("engine").join(FIXTURE));
        assert_eq!(parsed.out, Path::new("target/web-smoke/site"));
        assert_eq!(
            parsed.smoke,
            Some(PathBuf::from("target/web-smoke/shot.png"))
        );
        assert_eq!(
            parsed.content,
            Some(Path::new("target/web-smoke").join(PACKAGE))
        );
        let mut parsed = args("--manifest-path g/Cargo.toml --out web --smoke s.png").unwrap();
        assert!(!parsed.fixture);
        parsed.resolve(Path::new("engine"), Path::new("target"));
        assert_eq!(parsed.manifest_path, PathBuf::from("g/Cargo.toml"));
        assert_eq!(parsed.smoke, Some(PathBuf::from("s.png")));
        assert_eq!(parsed.content, None);
    }

    /// IO-16: the fixture's package holds its colour cells as a cooked texture in compressed
    /// blocks, at the path the fixture reads, and is the same bytes every time.
    /// IO-24: the dev page pins each package beside it that has leaves, under its name beside
    /// the page; a package without leaves leaves the page unpinned. The fixture's packages carry
    /// leaves, so the smoke plays the pinned path.
    #[test]
    fn the_dev_page_pins_its_packages_when_they_have_leaves() {
        let dir = std::env::temp_dir().join(format!("euc-xtask-pin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let index = dir.join("index.html");
        let digest_of = |bytes: &[u8]| {
            euc_io::PackageReader::from_bytes("p", bytes.to_vec(), euc_io::VerifyMode::Never)
                .unwrap()
                .digest()
                .unwrap()
        };
        let whole = fixture_package().unwrap();
        let ranged = fixture_ranged_package(true).unwrap();
        fs::write(&index, page("T")).unwrap();
        fs::write(dir.join(PACKAGE), &whole).unwrap();
        fs::write(dir.join(PACKAGE_ETC2), &ranged).unwrap();
        pin_dev_page(&index, &dir, &["index.html", PACKAGE, PACKAGE_ETC2]).unwrap();
        let html = fs::read_to_string(&index).unwrap();
        let line = format!(
            "<meta name=\"{CONTENT_DIGESTS_META}\" content=\"{PACKAGE} {}; {PACKAGE_ETC2} {}\">\n</head>",
            digest_of(&whole),
            digest_of(&ranged)
        );
        assert!(html.contains(&line), "{html}");
        // Pinned again, one meta, with the new digest.
        pin_dev_page(&index, &dir, &["index.html", PACKAGE]).unwrap();
        let html = fs::read_to_string(&index).unwrap();
        assert_eq!(html.matches(CONTENT_DIGESTS_META).count(), 1, "{html}");
        assert!(
            html.contains(&format!("{PACKAGE} {}\">", digest_of(&whole))),
            "{html}"
        );
        // A package without leaves: the page pins nothing.
        let mut writer = euc_io::PackageWriter::new(1, 0);
        writer
            .add(euc_io::PackageAsset {
                id: euc_asset_db::AssetId::from_path("a"),
                type_name: "euc.data".into(),
                path: Some("a".into()),
                locality: 0,
                levels: vec![vec![1; 10]],
            })
            .unwrap();
        fs::write(&index, page("T")).unwrap();
        fs::write(dir.join(PACKAGE), writer.finish().unwrap()).unwrap();
        pin_dev_page(&index, &dir, &["index.html", PACKAGE]).unwrap();
        assert!(!fs::read_to_string(&index)
            .unwrap()
            .contains(CONTENT_DIGESTS_META));
        // The smoke's page rewrite pins, or pins wrongly, and drops stale precompressed pages.
        fs::write(dir.join("index.html.br"), b"stale").unwrap();
        let pinned = repin_page(&dir, PACKAGE, &whole, false).unwrap();
        assert_eq!(pinned, digest_of(&whole).to_hex());
        assert!(!dir.join("index.html.br").exists());
        let wrong = repin_page(&dir, PACKAGE, &whole, true).unwrap();
        assert_ne!(wrong, pinned);
        assert!(fs::read_to_string(&index).unwrap().contains(&wrong));
        let _ = fs::remove_dir_all(&dir);
    }

    /// IO-24: a wrong pin must stop the page with the `WrongPackage` text, in the console too,
    /// with nothing loaded and nothing panicking.
    #[test]
    fn a_wrong_pin_must_stop_the_page_and_say_so() {
        let pinned = "ab".repeat(32);
        let line = format!(
            "The game could not start: wrong-pin/content.mpak: `content.mpak` is not the package this build expects: it has digest `{}` (build `...`), the page pins `{pinned}`; ...",
            "cd".repeat(32)
        );
        let console = format!("console: {line}");
        assert!(check_wrong_pin(&line, std::slice::from_ref(&console), &[], &pinned).is_ok());
        assert!(check_wrong_pin(
            "The game could not start: 404",
            std::slice::from_ref(&console),
            &[],
            &pinned
        )
        .is_err());
        assert!(check_wrong_pin(&line, &[], &[], &pinned).is_err());
        let loaded = ["euc: content start set in, 10 of 20 bytes over HTTP".to_string()];
        assert!(check_wrong_pin(&line, std::slice::from_ref(&console), &loaded, &pinned).is_err());
        let panic = "page: panicked at x".to_string();
        assert!(check_wrong_pin(&line, &[console, panic], &[], &pinned).is_err());
        assert!(check_pinned(&["euc: content pinned 0123456789abcdef (build 0)".into()]).is_ok());
        assert!(check_pinned(&[]).is_err());
    }

    /// IO-37: a refused signature must stop the page with the `Untrusted` text, in the console
    /// too, naming the fixture's key and the fault, with nothing loaded and nothing panicking.
    #[test]
    fn a_wrong_signature_must_stop_the_page_and_say_so() {
        let key = FixtureKey::trusted();
        let fault = "the package is not signed";
        let line = format!(
            "The game could not start: `content.mpak` is not signed with this game's content key {}: {fault}",
            key.id()
        );
        let console = format!("console: {line}");
        let errors = std::slice::from_ref(&console);
        assert!(check_wrong_signature(&line, errors, &[], fault).is_ok());
        let other = "its signature does not match";
        assert!(check_wrong_signature(&line, errors, &[], other).is_err());
        let another = line.replace(&key.id(), &FixtureKey::new("another").id());
        assert!(check_wrong_signature(&another, errors, &[], fault).is_err());
        assert!(check_wrong_signature(&line, &[], &[], fault).is_err());
        for loaded in [
            "euc: content start set in, 10 of 20 bytes over HTTP",
            "euc: content pinned 0123456789abcdef (build 0)",
            "euc: content signed by 0123456789abcdef (build 0)",
        ] {
            assert!(check_wrong_signature(&line, errors, &[loaded.into()], fault).is_err());
        }
        let panicked = [console.clone(), "page: panicked at x".to_string()];
        assert!(check_wrong_signature(&line, &panicked, &[], fault).is_err());
        // The line a page that checked its package logs.
        let signed = |id: &str| format!("euc: content signed by {id} (build 0)");
        assert!(check_signed(&[signed(&key.id())]).is_ok());
        assert!(check_signed(&[signed(&FixtureKey::new("another").id())]).is_err());
        assert!(check_signed(&[]).is_err());
    }

    /// IO-37: a build with a key must end in a wasm, and a release, that carry it.
    #[test]
    fn a_wasm_without_the_key_is_refused() {
        let value = FixtureKey::trusted().value();
        assert_eq!(value, FixtureKey::trusted().value(), "the same every run");
        let wasm = format!("\0asm{CONTENT_KEY_PREFIX}..{value}abc");
        assert!(check_wasm_key(wasm.as_bytes(), &value).is_ok());
        let other = FixtureKey::new("another").value();
        for wasm in ["\0asm", CONTENT_KEY_PREFIX, &other, &value[..79]] {
            let err = check_wasm_key(wasm.as_bytes(), &value).unwrap_err();
            assert!(
                err.contains("the game does not take its content key"),
                "{err}"
            );
            assert!(err.contains("euc_client::content_key!()"), "{err}");
        }
        let report = "wasm-opt: skipped\ncontent signature: checked with key 0123456789abcdef\n";
        assert!(check_release_key(report).is_ok());
        assert!(
            check_release_key("content signature: not checked (built without --key)\n").is_err()
        );
        assert!(check_release_key("").is_err());
        // A build without a key takes away one left in the environment.
        let env = |value: Option<&str>| {
            let mut build = Command::new("cargo");
            build.env(CONTENT_KEY_ENV, "stray");
            set_content_key(&mut build, value);
            build
                .get_envs()
                .find(|(name, _)| *name == CONTENT_KEY_ENV)
                .and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        };
        assert_eq!(env(None), None);
        assert_eq!(env(Some(&value)), Some(value));
        // The literals are packaging's.
        let packaging =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/build-ops/euc_package/src");
        let source = fs::read_to_string(packaging.join("content_key.rs")).unwrap();
        assert!(source.contains(&format!("CONTENT_KEY_ENV: &str = \"{CONTENT_KEY_ENV}\"")));
        assert!(source.contains(&format!(
            "CONTENT_KEY_PREFIX: &str = \"{CONTENT_KEY_PREFIX}\""
        )));
        let source = fs::read_to_string(packaging.join("web.rs")).unwrap();
        assert!(source.contains(&format!(
            "CONTENT_SIGNATURE: &str = \"{CONTENT_SIGNATURE}\""
        )));
        assert!(source.contains("{CONTENT_SIGNATURE}checked with key {key}"));
    }

    /// IO-37: `--key` signs a named game's `--content`; the fixture has a key of its own.
    #[test]
    fn web_key_arguments_parse() {
        let args = |s: &str| Args::parse(s.split_whitespace().map(String::from).collect());
        let game = "--manifest-path g/Cargo.toml --out web";
        let parsed = args(&format!("{game} --content c.mpak --key ../secret/game.key")).unwrap();
        assert_eq!(parsed.key, Some(PathBuf::from("../secret/game.key")));
        assert_eq!(args(game).unwrap().key, None);
        assert!(args(&format!("{game} --content c.mpak --key")).is_err());
        let err = args(&format!("{game} --key k")).unwrap_err();
        assert!(err.contains("--content"), "{err}");
        let err = args("--smoke --key k").unwrap_err();
        assert!(err.contains("a key of its own"), "{err}");
    }

    #[test]
    fn the_fixture_package_holds_its_cells() {
        use euc_io::{PackageReader, VerifyMode};
        let bytes = fixture_package().unwrap();
        assert_eq!(bytes, fixture_package().unwrap());
        let fixture = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/web_2d/src/main.rs"),
        )
        .unwrap();
        assert!(
            fixture.contains(&format!("\"{FIXTURE_CELLS}\"")),
            "the fixture reads {FIXTURE_CELLS}"
        );
        let reader = PackageReader::from_bytes(PACKAGE, bytes, VerifyMode::Always).unwrap();
        assert!(reader.verify_all().unwrap().ok());
        assert!(reader
            .blocks()
            .iter()
            .all(|b| b.codec == euc_io::package::Codec::Zstd as u8));
        let id = reader.lookup_path(FIXTURE_CELLS).unwrap();
        let asset = reader.assets().find(|a| a.id == id).unwrap();
        assert_eq!(
            asset.type_code,
            euc_io::package::type_code(euc_asset_db::types::TEXTURE)
        );
        let texture =
            euc_asset_format::CookedTexture::decode(&reader.read_level(id, 0).unwrap()).unwrap();
        assert_eq!((texture.width, texture.height), (96, 16));
        let rgba = texture.level_rgba8(0).unwrap();
        for (cell, colour) in FIXTURE_COLOURS.iter().enumerate() {
            let at = (5 * 96 + cell * 16 + 7) * 4;
            assert_eq!(&rgba[at..at + 4], colour, "cell {cell}");
        }
    }

    #[test]
    fn a_missing_package_must_be_said_on_the_page_and_in_the_console() {
        let line = "The game could not start: the content package content.mpak could not be fetched (HTTP 404 Not Found): ...";
        let console = format!("console: {}", &line[26..]);
        let fetch =
            "log: Failed to load resource: 404 (Not Found) http://127.0.0.1/missing/content.mpak"
                .to_string();
        assert!(check_missing_package(line, &[fetch.clone(), console.clone()], PACKAGE).is_ok());
        let err = check_missing_package(
            "Loading Web smoke 2D...",
            std::slice::from_ref(&console),
            PACKAGE,
        )
        .unwrap_err();
        assert!(err.contains("not that content.mpak"), "{err}");
        // The browser's own 404 line is not the client saying so.
        let err = check_missing_package(line, std::slice::from_ref(&fetch), PACKAGE).unwrap_err();
        assert!(err.contains("console did not say so"), "{err}");
        let panic = "console: panicked at src/web.rs:1:1: content.mpak 404".to_string();
        let err = check_missing_package(line, &[console.clone(), panic], PACKAGE).unwrap_err();
        assert!(err.contains("panicked"), "{err}");
        // A web release's page fetches its hashed package, which the line must name (PKG-24).
        let hashed = "content.0123456789abcdef.mpak";
        let err = check_missing_package(line, std::slice::from_ref(&console), hashed).unwrap_err();
        assert!(err.contains(hashed), "{err}");
        let line = line.replace(PACKAGE, hashed);
        let console = format!("console: {}", &line[26..]);
        assert!(check_missing_package(&line, &[console], hashed).is_ok());
    }

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    /// RHI-34 C8: each run's page must name the backend its Chromium switch asks for.
    #[test]
    fn a_page_on_the_wrong_backend_fails_the_smoke() {
        let events = [
            console("info", "euc: gpu backend webgpu"),
            console("warning", "euc: gpu backend gl"),
        ];
        assert_eq!(console_lines(&events), lines(&["euc: gpu backend webgpu"]));
        let webgpu = lines(&[
            "euc: gpu backend webgpu",
            "euc: gpu adapter SwiftShader Device (Subzero) (cpu, 5.0.0)",
        ]);
        assert!(check_backend(&webgpu, PageGpu::WebGpu).is_ok());
        assert_eq!(adapter_lines(&webgpu).len(), 1);
        // VER-40 C1: a WebGPU run must name its adapter; a retry line is not that.
        let unnamed = lines(&["euc: gpu backend webgpu", "euc: gpu adapter retry 1"]);
        let err = check_backend(&unnamed, PageGpu::WebGpu).unwrap_err();
        assert!(err.contains("did not name its WebGPU adapter"), "{err}");
        let blank = lines(&["euc: gpu backend webgpu", "euc: gpu adapter  (cpu, )"]);
        let err = check_backend(&blank, PageGpu::WebGpu).unwrap_err();
        assert!(err.contains("did not name its WebGPU adapter"), "{err}");
        assert!(check_backend(&lines(&["x", "euc: gpu backend gl"]), PageGpu::Gl).is_ok());
        let err = check_backend(&lines(&["euc: gpu backend gl"]), PageGpu::WebGpu).unwrap_err();
        assert!(err.contains("--enable-unsafe-webgpu"), "{err}");
        let err = check_backend(&lines(&["euc: gpu backend webgpu"]), PageGpu::Gl).unwrap_err();
        assert!(err.contains("--disable-features=WebGPU"), "{err}");
        let err = check_backend(&[], PageGpu::Gl).unwrap_err();
        assert!(err.contains("did not name"), "{err}");
    }

    /// RHI-34 S1: frame counts must rise from line to line, and the key's frame must follow.
    #[test]
    fn the_frame_counts_must_rise_across_the_loss() {
        let good = lines(&[
            "euc: frames drawn 3",
            "euc: gpu device recovered",
            "euc: frames drawn 9",
            "euc: the key reached the game (frame 40)",
        ]);
        assert!(check_frames(&good).is_ok());
        let err = check_frames(&good[..3]).unwrap_err();
        assert!(err.contains("did not reach"), "{err}");
        let err = check_frames(&[good[0].clone(), good[3].clone()]).unwrap_err();
        assert!(err.contains("1 times"), "{err}");
        let frozen = lines(&[
            "euc: frames drawn 3",
            "euc: frames drawn 3",
            "euc: the key reached the game (frame 40)",
        ]);
        let err = check_frames(&frozen).unwrap_err();
        assert!(err.contains("no frame was drawn"), "{err}");
        let early = lines(&[
            "euc: frames drawn 3",
            "euc: frames drawn 9",
            "euc: the key reached the game (frame 5)",
        ]);
        assert!(check_frames(&early).is_err());
    }

    /// RHI-34 S3: a flat shot is not judged on WebGPU; a drawn one is.
    #[test]
    fn only_a_flat_shot_goes_unjudged() {
        let png = |pixels: &[[u8; 3]]| {
            let mut image = image::RgbImage::new(2, 1);
            for (i, p) in pixels.iter().enumerate() {
                image.put_pixel(i as u32, 0, image::Rgb(*p));
            }
            let mut out = std::io::Cursor::new(Vec::new());
            image.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert!(is_flat(&png(&[[0, 0, 0], [0, 0, 0]])));
        assert!(!is_flat(&png(&[[0, 0, 0], [255, 0, 0]])));
        assert!(is_flat(b"not a png"));
    }

    /// RHI-34 C8: the fixture's loss must be recovered, with no validation errors either side.
    /// VER-36: the golden is recorded, so a missing one fails and names its path.
    #[test]
    fn a_missing_golden_fails_and_names_its_path() {
        let dir = std::env::temp_dir().join(format!("euc-ver36-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let golden = dir.join("web_2d.png");
        let shot = dir.join("shot.png");
        let err = super::golden_present(&golden, &shot).unwrap_err();
        assert!(err.contains(&golden.display().to_string()), "{err}");
        assert!(err.contains("shot.png"), "{err}");
        std::fs::write(&golden, b"png").unwrap();
        assert!(super::golden_present(&golden, &shot).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The recorded golden is in the protected `goldens/` and is there.
    #[test]
    fn the_fixture_golden_is_in_the_protected_goldens() {
        assert!(super::FIXTURE_GOLDEN.starts_with("../goldens/"));
        let engine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert!(engine.join(super::FIXTURE_GOLDEN).is_file());
    }

    /// R1 of the #907 review, and VER-43: SwiftShader at the golden's size is compared within the
    /// golden's limits, a named hardware adapter at that size off Linux within the hardware ones.
    #[test]
    fn the_golden_compares_swiftshader_and_a_hardware_adapter_at_its_size_with_their_own_limits() {
        use super::{golden_verdict, GoldenLimits, GoldenVerdict};
        // The adapter lines of the Linux ci logs and of Ollie's Windows run.
        let swiftshader = "euc: gpu adapter ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero) (0x0000C0DE)), SwiftShader driver) (cpu,  WebGL 2.0 (OpenGL ES 3.0 Chromium))";
        let d3d11 = "euc: gpu adapter ANGLE (Intel, Intel(R) Iris(R) Xe Graphics (0x00009A49) Direct3D11 vs_5_0 ps_5_0, D3D11) (integrated, WebGL 2.0 (OpenGL ES 3.0 Chromium))";
        let golden = (960, 340);
        assert_eq!(
            golden_verdict(Some(swiftshader), golden, golden, true, false),
            GoldenVerdict::Compare(GoldenLimits::Software)
        );
        assert_eq!(
            golden_verdict(Some(swiftshader), golden, golden, false, false),
            GoldenVerdict::Compare(GoldenLimits::Software)
        );
        assert!(matches!(
            golden_verdict(Some(swiftshader), (936, 442), golden, true, false),
            GoldenVerdict::Fail(why) if why.contains("936x442")
        ));
        assert!(matches!(
            golden_verdict(Some(d3d11), (936, 442), golden, false, false),
            GoldenVerdict::Skip(why) if why.contains("Iris") && why.contains("936x442")
        ));
        assert!(matches!(
            golden_verdict(Some(swiftshader), (936, 442), golden, false, false),
            GoldenVerdict::Skip(_)
        ));
        // Off Linux a hardware adapter at the golden's size is compared within the hardware
        // limits (VER-43), with or without the override.
        assert_eq!(
            golden_verdict(Some(d3d11), golden, golden, false, false),
            GoldenVerdict::Compare(GoldenLimits::Hardware)
        );
        assert_eq!(
            golden_verdict(Some(d3d11), golden, golden, false, true),
            GoldenVerdict::Compare(GoldenLimits::Hardware)
        );
        assert!(matches!(
            golden_verdict(None, golden, golden, false, false),
            GoldenVerdict::Skip(_)
        ));
    }

    /// E2 of the #907 review: on Linux, where ci's default switches always give SwiftShader, a
    /// missing or hardware adapter line fails, unless EUC_SMOKE_CHROME_ARGS chose the switches.
    #[test]
    fn on_linux_only_the_override_lets_a_hardware_or_unnamed_adapter_skip() {
        use super::{golden_verdict, GoldenLimits, GoldenVerdict, SMOKE_SWITCHES_VAR};
        let vulkan = "euc: gpu adapter ANGLE (NVIDIA, Vulkan 1.3.277 (NVIDIA GeForce RTX 3060), NVIDIA) (discrete, WebGL 2.0 (OpenGL ES 3.0 Chromium))";
        let golden = (960, 340);
        assert!(matches!(
            golden_verdict(Some(vulkan), golden, golden, true, false),
            GoldenVerdict::Fail(why) if why.contains("RTX 3060") && why.contains(SMOKE_SWITCHES_VAR)
        ));
        assert!(matches!(
            golden_verdict(None, golden, golden, true, false),
            GoldenVerdict::Fail(why) if why.contains("an adapter it did not name")
        ));
        // Under the override a hardware adapter at the golden's size is compared within the
        // hardware limits (VER-43); at another size it is skipped.
        assert_eq!(
            golden_verdict(Some(vulkan), golden, golden, true, true),
            GoldenVerdict::Compare(GoldenLimits::Hardware)
        );
        assert!(matches!(
            golden_verdict(Some(vulkan), (1024, 512), golden, true, true),
            GoldenVerdict::Skip(why) if why.contains("RTX 3060") && why.contains("1024x512")
        ));
        assert!(matches!(
            golden_verdict(None, golden, golden, true, true),
            GoldenVerdict::Skip(_)
        ));
    }

    #[test]
    fn the_validation_error_lines_carry_their_text() {
        let lines: Vec<String> = [
            "euc: validation errors 1",
            "euc: validation error: RhiValidationError { message: \"bad\" }",
            "euc: frames drawn 3",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            super::validation_error_lines(&lines),
            ["euc: validation error: RhiValidationError { message: \"bad\" }"]
        );
    }

    #[test]
    fn a_recovery_needs_the_line_and_no_validation_errors() {
        let good = lines(&[
            "euc: validation errors 0",
            "euc: gpu device recovered",
            "euc: validation errors 0",
        ]);
        assert!(check_recovery(&good).is_ok());
        let shown = evidence(&good);
        assert!(
            shown
                .iter()
                .any(|l| l.contains("euc: gpu device recovered")),
            "{shown:?}"
        );
        let err = check_recovery(&good[..1]).unwrap_err();
        assert!(err.contains("recovered"), "{err}");
        let err = check_recovery(&good[..2]).unwrap_err();
        assert!(err.contains("1 times"), "{err}");
        let bad = lines(&[
            "euc: validation errors 0",
            "euc: gpu device recovered",
            "euc: validation errors 3",
        ]);
        let err = check_recovery(&bad).unwrap_err();
        assert!(err.contains("3 validation errors"), "{err}");
    }

    /// A frame check line with the fixture's quadrant colours and `marker` at the middle.
    fn check_line(label: &str, marker: [u8; 3]) -> String {
        let point = |name: &str, at: [u32; 2], c: [u8; 3]| {
            format!(" {name}@{},{}={},{},{}", at[0], at[1], c[0], c[1], c[2])
        };
        let cell = |i: usize| {
            let [r, g, b, _] = FIXTURE_COLOURS[i];
            [r, g, b]
        };
        format!(
            "euc: frame check {label}{}{}{}{}{}",
            point("marker", [1, 1], marker),
            point("q0", [0, 0], cell(0)),
            point("q1", [2, 0], cell(1)),
            point("q2", [0, 2], cell(2)),
            point("q3", [2, 2], cell(3)),
        )
    }

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];

    /// VER-40: the WebGPU run fails when the marker's colour is wrong after the key, judged
    /// from the page's own frame checks.
    #[test]
    fn the_frame_checks_want_a_red_then_a_green_marker() {
        let good = vec![check_line("recovered", RED), check_line("key", GREEN)];
        let key = check_frame_colours(&good).unwrap();
        assert_eq!(key.label, "key");
        assert_eq!(key.points[0], ("marker".to_string(), [1, 1], GREEN));
        assert!(evidence(&good).len() == 2);

        let still_red = vec![check_line("recovered", RED), check_line("key", RED)];
        let err = check_frame_colours(&still_red).unwrap_err();
        assert!(
            err.contains("not green on the frame that drew the key"),
            "{err}"
        );

        let early = vec![check_line("recovered", GREEN), check_line("key", GREEN)];
        let err = check_frame_colours(&early).unwrap_err();
        assert!(err.contains("not red after the recovery"), "{err}");

        let mut wrong_quadrant = check_line("key", GREEN);
        wrong_quadrant = wrong_quadrant.replace("q2@0,2=48,160,96", "q2@0,2=0,0,0");
        let err = check_frame_colours(&[check_line("recovered", RED), wrong_quadrant]).unwrap_err();
        assert!(err.contains("quadrant q2"), "{err}");

        let err = check_frame_colours(&good[..1]).unwrap_err();
        assert!(err.contains("no frame check key"), "{err}");

        let failed = vec![
            check_line("recovered", RED),
            "euc: frame check key failed: the window's images cannot be copied here".to_string(),
        ];
        let err = check_frame_colours(&failed).unwrap_err();
        assert!(err.contains("key failed: the window's images"), "{err}");

        let unread = vec![
            check_line("recovered", RED),
            "euc: frame check key marker@1,1=none".to_string(),
        ];
        let err = check_frame_colours(&unread).unwrap_err();
        assert!(err.contains("read no colour at marker"), "{err}");
    }

    /// VER-40: on WebGL2 the screenshot shows the colours the page read, where it read them.
    #[test]
    fn the_screenshot_must_match_the_frame_check() {
        // A 3x3 drawing shown at twice its size from (2, 2) in an 8x8 screenshot.
        let check =
            check_frame_colours(&[check_line("recovered", RED), check_line("key", GREEN)]).unwrap();
        let place = ShotPlace {
            drawing: [3.0, 3.0],
            css: [1.0, 1.0, 3.0, 3.0],
            ratio: 2.0,
        };
        let shot = |marker: [u8; 3]| {
            let mut image = image::RgbImage::new(8, 8);
            for (name, at, colour) in &check.points {
                let colour = if name == "marker" { marker } else { *colour };
                let [x, y] = place.pixel(*at);
                image.put_pixel(x, y, image::Rgb(colour));
            }
            let mut out = std::io::Cursor::new(Vec::new());
            image.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert_eq!(place.pixel([1, 1]), [5, 5]);
        assert!(check_shot_against(&shot(GREEN), &check, place).is_ok());
        let err = check_shot_against(&shot(RED), &check, place).unwrap_err();
        assert!(err.contains("shows [255, 0, 0] at marker"), "{err}");
        let small = ShotPlace {
            ratio: 4.0,
            ..place
        };
        let err = check_shot_against(&shot(GREEN), &check, small).unwrap_err();
        assert!(err.contains("outside the screenshot"), "{err}");
    }

    fn console(kind: &str, text: &str) -> serde_json::Value {
        serde_json::json!({
            "method": "Runtime.consoleAPICalled",
            "params": { "type": kind, "args": [{ "type": "string", "value": text }] }
        })
    }

    #[test]
    fn a_panic_on_start_fails_the_smoke_with_its_text() {
        // What euc_client's panic hook and a trapped module leave in the page.
        let panic = "panicked at src/main.rs:12:5:\nthe fixture panics on start";
        let events = [
            console("log", "web-smoke-2d: memory: pc_min budgets"),
            console("warning", "The AudioContext was not allowed to start."),
            console("error", panic),
            serde_json::json!({
                "method": "Runtime.exceptionThrown",
                "params": { "exceptionDetails": { "text": "Uncaught",
                    "exception": { "description": "RuntimeError: unreachable" } } }
            }),
            serde_json::json!({
                "method": "Log.entryAdded",
                "params": { "entry": { "level": "verbose", "text": "GPU stall due to ReadPixels" } }
            }),
        ];
        let errors = page_errors(&events);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(
            errors[0].contains("the fixture panics on start"),
            "{errors:?}"
        );
        assert!(
            errors[1].contains("RuntimeError: unreachable"),
            "{errors:?}"
        );
        let message = failure("the page logged errors", &errors);
        assert!(message.contains(panic), "{message}");
        assert_eq!(page_warnings(&events).len(), 1);
    }

    fn audio_context(method: &str, id: &str, state: &str) -> serde_json::Value {
        serde_json::json!({
            "method": method,
            "params": { "context": { "contextId": id, "contextType": "realtime", "contextState": state } }
        })
    }

    #[test]
    fn the_autoplay_warning_fails_the_smoke() {
        let warning = "The AudioContext was not allowed to start. It must be resumed (or created) \
                       after a user gesture on the page. https://goo.gl/7K7WLu";
        for fixture in [false, true] {
            let events = [
                audio_context("WebAudio.contextCreated", "a", "running"),
                serde_json::json!({
                    "method": "Log.entryAdded",
                    "params": { "entry": { "level": "warning", "text": warning, "url": "" } }
                }),
            ];
            let err = check_audio(&events, fixture).unwrap_err();
            assert!(
                err.contains("before a gesture") && err.contains(warning),
                "{err}"
            );
            let events = [console("warning", warning)];
            assert!(check_audio(&events, fixture).is_err());
        }
        // Other warnings, such as SwiftShader's, pass.
        let events = [console("warning", "GPU stall due to ReadPixels")];
        assert!(check_audio(&events, false).is_ok());
    }

    #[test]
    fn a_fixture_needs_a_running_audio_context() {
        // No context: a game that is not the fixture may play no sound at all.
        assert!(check_audio(&[], false).is_ok());
        let err = check_audio(&[], true).unwrap_err();
        assert!(err.contains("not running"), "{err}");
        // Made suspended and never resumed.
        let suspended = [audio_context("WebAudio.contextCreated", "a", "suspended")];
        let err = check_audio(&suspended, true).unwrap_err();
        assert!(err.contains("suspended"), "{err}");
        // Resumed by the key press.
        let resumed = [
            audio_context("WebAudio.contextCreated", "a", "suspended"),
            audio_context("WebAudio.contextChanged", "a", "running"),
        ];
        assert!(check_audio(&resumed, true).is_ok());
        // Made on the key press, running from the start.
        let made = [audio_context("WebAudio.contextCreated", "b", "running")];
        assert!(check_audio(&made, true).is_ok());
        // A context that ran and then went away does not count.
        let gone = [
            audio_context("WebAudio.contextCreated", "b", "running"),
            serde_json::json!({
                "method": "WebAudio.contextWillBeDestroyed",
                "params": { "contextId": "b" }
            }),
        ];
        assert!(check_audio(&gone, true).is_err());
    }

    fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_fn(width, height, |x, y| image::Rgb(pixel(x, y)));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_flat_page_or_a_red_marker_fails_the_shot() {
        let flat = png(8, 8, |_, _| [0, 0, 0]);
        assert!(check_shot(&flat, false).unwrap_err().contains("flat"));
        let marked = |marker: [u8; 3]| {
            png(9, 9, move |x, y| {
                if (x, y) == (4, 4) {
                    marker
                } else {
                    [32, 64, 160]
                }
            })
        };
        assert!(check_shot(&marked([0, 255, 0]), true).is_ok());
        assert!(check_shot(&marked([255, 0, 0]), true)
            .unwrap_err()
            .contains("did not reach"));
        assert!(check_shot(&marked([9, 9, 9]), true)
            .unwrap_err()
            .contains("not the fixture"));
        // A game that is not the fixture only has to draw something.
        assert!(check_shot(&marked([255, 0, 0]), false).is_ok());
    }

    #[test]
    fn base64_decodes_what_devtools_sends() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVsbG8hIQ==").unwrap(), b"hello!!");
        assert_eq!(base64_decode("YWJj").unwrap(), b"abc");
        assert_eq!(base64_decode("").unwrap(), b"");
        assert!(base64_decode("abc").is_none());
        assert!(base64_decode("a*bc").is_none());
    }

    #[test]
    fn the_wait_script_reports_a_failed_start() {
        let script = wait_script(true);
        assert!(script.contains("The game could not start"), "{script}");
        assert!(
            script.contains(&format!("frames >= {SMOKE_FRAMES}")),
            "{script}"
        );
    }

    #[test]
    fn the_binary_is_picked_by_name_or_alone() {
        assert_eq!(
            pick_bin("walker", &["walker", "tool"], None).unwrap(),
            "walker"
        );
        assert_eq!(pick_bin("walker", &["game"], None).unwrap(), "game");
        assert_eq!(pick_bin("walker", &["a", "b"], Some("b")).unwrap(), "b");
        assert!(pick_bin("walker", &["a", "b"], None)
            .unwrap_err()
            .contains("--bin"));
        assert!(pick_bin("walker", &[], None).is_err());
        assert!(pick_bin("walker", &["a"], Some("c")).is_err());
    }

    #[test]
    fn requests_stay_inside_the_folder() {
        let dir = Path::new("site");
        assert_eq!(file_for(dir, "/"), Some(dir.join("index.html")));
        assert_eq!(file_for(dir, "/game.js?v=1"), Some(dir.join("game.js")));
        assert_eq!(file_for(dir, "/../secret"), None);
        assert_eq!(file_for(dir, "/a/../../b"), None);
    }

    fn get(port: u16, path: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        String::from_utf8_lossy(&reply).into_owned()
    }

    #[test]
    fn the_server_sends_wasm_as_application_wasm() {
        let dir = std::env::temp_dir().join(format!("euc-xtask-web-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("game_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();
        fs::write(dir.join("index.html"), page("Test")).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(listener.local_addr().unwrap().ip().is_loopback());
        let port = listener.local_addr().unwrap().port();
        let root = dir.clone();
        std::thread::spawn(move || listen(&listener, &root, false));
        // A connection that never sends a request, as a browser's preconnect, holds up nothing.
        let _idle = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let wasm = get(port, "/game_bg.wasm");
        assert!(wasm.starts_with("HTTP/1.1 200 OK"), "{wasm}");
        assert!(
            wasm.contains("Content-Type: application/wasm\r\n"),
            "{wasm}"
        );
        assert!(wasm.contains("Content-Length: 8\r\n"), "{wasm}");
        let index = get(port, "/");
        assert!(index.contains("Content-Type: text/html"), "{index}");
        assert!(index.contains("euc-canvas"), "{index}");
        assert!(get(port, "/../Cargo.toml").starts_with("HTTP/1.1 404"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn get_with(port: u16, path: &str, accepts: &str) -> Vec<u8> {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: {accepts}\r\n\r\n"
        )
        .unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        reply
    }

    /// PKG-24: a web release keeps `.br` and `.gz` beside each file; the server sends the one
    /// the request accepts, as a static host set up for them does.
    #[test]
    fn the_server_sends_a_precompressed_file_the_request_accepts() {
        let dir = std::env::temp_dir().join(format!("euc-xtask-web-enc-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("game.wasm"), b"plain").unwrap();
        fs::write(dir.join("game.wasm.br"), b"brotli").unwrap();
        fs::write(dir.join("game.wasm.gz"), b"gzipped").unwrap();
        fs::write(dir.join("index.html"), b"page").unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let root = dir.clone();
        std::thread::spawn(move || listen(&listener, &root, false));
        let reply = |path: &str, accepts: &str| {
            String::from_utf8_lossy(&get_with(port, path, accepts)).into_owned()
        };
        let br = reply("/game.wasm", "gzip, deflate, br");
        assert!(br.contains("Content-Encoding: br\r\n"), "{br}");
        assert!(br.contains("Content-Type: application/wasm\r\n"), "{br}");
        assert!(br.contains("Vary: Accept-Encoding\r\n"), "{br}");
        assert!(br.ends_with("\r\n\r\nbrotli"), "{br}");
        let gz = reply("/game.wasm", "gzip, deflate");
        assert!(gz.contains("Content-Encoding: gzip\r\n"), "{gz}");
        assert!(gz.ends_with("\r\n\r\ngzipped"), "{gz}");
        let refused = reply("/game.wasm", "br;q=0, gzip");
        assert!(refused.ends_with("\r\n\r\ngzipped"), "{refused}");
        let plain = reply("/game.wasm", "identity");
        assert!(!plain.contains("Content-Encoding"), "{plain}");
        assert!(plain.ends_with("\r\n\r\nplain"), "{plain}");
        // Nothing beside the page: it goes as it is.
        let page = reply("/", "gzip, br");
        assert!(!page.contains("Content-Encoding"), "{page}");
        assert!(page.ends_with("\r\n\r\npage"), "{page}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// IO-17: a browser reads a package in range chunks with range requests, of the file itself
    /// whatever copies are beside it.
    #[test]
    fn the_server_answers_a_byte_range_from_the_file_itself() {
        let dir = std::env::temp_dir().join(format!("euc-xtask-web-range-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("content.mpak"), b"0123456789").unwrap();
        fs::write(dir.join("content.mpak.br"), b"brotli").unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let root = dir.clone();
        std::thread::spawn(move || listen(&listener, &root, false));
        let ranged = |range: &str| {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            write!(
                stream,
                "GET /content.mpak HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: br\r\nRange: {range}\r\n\r\n"
            )
            .unwrap();
            let mut reply = Vec::new();
            stream.read_to_end(&mut reply).unwrap();
            String::from_utf8_lossy(&reply).into_owned()
        };
        let part = ranged("bytes=2-5");
        assert!(part.starts_with("HTTP/1.1 206 Partial Content"), "{part}");
        assert!(part.contains("Content-Range: bytes 2-5/10\r\n"), "{part}");
        assert!(!part.contains("Content-Encoding"), "{part}");
        assert!(part.ends_with("\r\n\r\n2345"), "{part}");
        // Past the end is clipped, as a package's last chunk is.
        assert!(ranged("bytes=8-99").ends_with("\r\n\r\n89"));
        assert!(ranged("bytes=7-").ends_with("\r\n\r\n789"));
        assert!(ranged("bytes=-3").ends_with("\r\n\r\n789"));
        let refused = ranged("bytes=10-12");
        assert!(refused.starts_with("HTTP/1.1 416"), "{refused}");
        assert!(
            refused.contains("Content-Range: bytes */10\r\n"),
            "{refused}"
        );
        assert!(ranged("bytes=0-1,4-5").starts_with("HTTP/1.1 416"));
        let whole = get(port, "/content.mpak");
        assert!(whole.contains("Accept-Ranges: bytes\r\n"), "{whole}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// VER-52: a range answer seeks to its start and reads only its bytes, never the whole file.
    #[test]
    fn a_range_answer_reads_only_its_range() {
        struct Counted {
            inner: std::io::Cursor<Vec<u8>>,
            read: u64,
            furthest: u64,
        }
        impl Read for Counted {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.inner.read(buf)?;
                self.read += n as u64;
                self.furthest = self.furthest.max(self.inner.position());
                Ok(n)
            }
        }
        impl Seek for Counted {
            fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
                self.inner.seek(to)
            }
        }
        let bytes: Vec<u8> = (0..=255u8).cycle().take(1 << 20).collect();
        let mut source = Counted {
            inner: std::io::Cursor::new(bytes.clone()),
            read: 0,
            furthest: 0,
        };
        let range = super::byte_range("bytes=1000-1999", bytes.len() as u64).unwrap();
        let body = super::read_range(&mut source, range.start, range.end).unwrap();
        assert_eq!(body, bytes[1000..2000]);
        assert_eq!(source.read, 1000, "read past the range");
        assert_eq!(source.furthest, 2000, "read past the range");
    }

    /// VER-52: the smoke wants the first-frame mark `xtask web-budget` reads, exactly once.
    #[test]
    fn the_smoke_wants_exactly_one_first_frame_mark() {
        assert!(check_first_frame_mark(&serde_json::json!(1)).is_ok());
        for count in [
            serde_json::json!(0),
            serde_json::json!(2),
            serde_json::Value::Null,
        ] {
            let err = check_first_frame_mark(&count).unwrap_err();
            assert!(
                err.contains("euc:first-frame") && err.contains("VER-52"),
                "{err}"
            );
        }
    }

    /// VER-52's warm runs: a static host's caching, hashed files for a year and the page
    /// revalidated; the smokes keep `no-store`.
    #[test]
    fn budget_mode_sends_hashed_files_immutable_and_the_page_no_cache() {
        use super::{cache_control, Caching};
        let year = "public, max-age=31536000, immutable";
        assert_eq!(
            cache_control("/game.0123456789abcdef.js", Caching::Static),
            year
        );
        assert_eq!(
            cache_control("/content.0123456789abcdef.mpak", Caching::Static),
            year
        );
        assert_eq!(
            cache_control("/game_bg.0123456789abcdef.wasm", Caching::Static),
            year
        );
        assert_eq!(cache_control("/", Caching::Static), "no-cache");
        assert_eq!(cache_control("/index.html", Caching::Static), "no-cache");
        assert_eq!(cache_control("/game.js", Caching::Static), "no-cache");
        assert_eq!(
            cache_control("/game.0123456789abcdeg.js", Caching::Static),
            "no-cache"
        );
        assert_eq!(
            cache_control("/game.0123456789abcdef.js", Caching::NoStore),
            "no-store"
        );
        // The headers the server sends.
        let dir = std::env::temp_dir().join(format!("euc-xtask-web-cache-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.html"), b"page").unwrap();
        fs::write(dir.join("game.0123456789abcdef.js"), b"js").unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let root = dir.clone();
        std::thread::spawn(move || super::listen_with(&listener, &root, false, Caching::Static));
        assert!(get(port, "/").contains("Cache-Control: no-cache\r\n"));
        let js = get(port, "/game.0123456789abcdef.js");
        assert!(js.contains(&format!("Cache-Control: {year}\r\n")), "{js}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_a_precompressed_copy_must_arrive_compressed() {
        let dir =
            std::env::temp_dir().join(format!("euc-xtask-web-precomp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("game.1.wasm.gz"), b"x").unwrap();
        let entry = |name: &str, encoded: u64, decoded: u64| {
            serde_json::json!([format!("http://127.0.0.1:1/{name}"), encoded, decoded, 200])
        };
        let ok = serde_json::json!([entry("game.1.wasm", 10, 40), entry("game.js", 40, 40)]);
        assert!(check_precompressed(&dir, &ok).is_ok());
        let plain = serde_json::json!([entry("game.1.wasm?v=2", 40, 40)]);
        let err = check_precompressed(&dir, &plain).unwrap_err();
        assert!(
            err.contains("game.1.wasm") && err.contains("40 of 40"),
            "{err}"
        );
        // A range of a package is of the file itself (IO-17); the whole package is still held to
        // its precompressed copy, and a range of the wasm is not the wasm loaded.
        fs::write(dir.join("content.1.mpak.gz"), b"x").unwrap();
        let part =
            |name: &str| serde_json::json!([format!("http://127.0.0.1:1/{name}"), 4096, 4096, 206]);
        let (wasm, header) = (entry("game.1.wasm", 10, 40), part("content.1.mpak"));
        let package = |encoded| entry("content.1.mpak", encoded, 9000);
        let ranged = serde_json::json!([wasm, header, package(5000)]);
        assert_eq!(check_precompressed(&dir, &ranged), Ok(()));
        let whole = serde_json::json!([wasm, header, package(9000)]);
        let err = check_precompressed(&dir, &whole).unwrap_err();
        assert!(err.contains("9000 of 9000"), "{err}");
        let err = check_precompressed(&dir, &serde_json::json!([part("game.1.wasm")])).unwrap_err();
        assert!(err.contains("no wasm"), "{err}");
        // Nothing loaded proves nothing.
        let err = check_precompressed(&dir, &serde_json::json!([])).unwrap_err();
        assert!(err.contains("no wasm"), "{err}");
        // xtask web's own folder has no precompressed files.
        fs::remove_file(dir.join("game.1.wasm.gz")).unwrap();
        assert!(check_precompressed(&dir, &plain).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_package_argument_parses() {
        let args = |s: &str| Args::parse(s.split_whitespace().map(String::from).collect());
        let parsed = args("--manifest-path g/Cargo.toml --out web --package rel --serve").unwrap();
        assert_eq!(parsed.package, Some(PathBuf::from("rel")));
        assert_eq!(parsed.serve, Some(DEFAULT_PORT));
        // A named game names its release folder.
        assert!(args("--manifest-path g/Cargo.toml --out web --package").is_err());
        assert!(args("--manifest-path g/Cargo.toml --out web --package --serve").is_err());
        // The fixture's goes under the target folder.
        let mut parsed = args("--smoke --package").unwrap();
        assert!(parsed.fixture);
        parsed.resolve(Path::new("engine"), Path::new("target"));
        assert_eq!(
            parsed.package,
            Some(Path::new("target/web-smoke").join("release"))
        );
        let mut parsed = args("--package --smoke s.png").unwrap();
        parsed.resolve(Path::new("engine"), Path::new("target"));
        assert_eq!(parsed.smoke, Some(PathBuf::from("s.png")));
        assert!(parsed.package.is_some());
        let parsed = args("--manifest-path g/Cargo.toml --out web").unwrap();
        assert_eq!(parsed.package, None);
    }

    #[test]
    fn a_game_outside_the_engine_builds_under_the_engine_target() {
        let engine = Path::new("/no/such/engine");
        let target = engine.join("target");
        let game = Path::new("/no/such/games/my game");
        let mut args = Args::default();
        let dir = build_target(&args, &target, engine, game, false).unwrap();
        assert!(
            dir.starts_with(target.join(GAME_TARGETS)),
            "{}",
            dir.display()
        );
        let key = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            key.starts_with("my_game-") && key.len() == "my_game-".len() + 16,
            "{key}"
        );
        // The same game gets the same folder; another of the same name another.
        assert_eq!(
            build_target(&args, &target, engine, game, false),
            Some(dir.clone())
        );
        let other = build_target(
            &args,
            &target,
            engine,
            Path::new("/elsewhere/my game"),
            false,
        );
        assert_ne!(other, Some(dir));
        // The engine's own fixtures, and CARGO_TARGET_DIR in the process or the build's
        // variables, leave the folder to cargo.
        assert_eq!(build_target(&args, &target, engine, engine, false), None);
        assert_eq!(build_target(&args, &target, engine, game, true), None);
        args.cargo_env = vec![("CARGO_TARGET_DIR".into(), "/t".into())];
        assert_eq!(build_target(&args, &target, engine, game, false), None);
        // --target-dir wins over all of them.
        args.target_dir = Some(PathBuf::from("/mine"));
        assert_eq!(
            build_target(&args, &target, engine, engine, true),
            Some(PathBuf::from("/mine"))
        );
    }

    #[test]
    fn the_page_and_target_dir_flags_are_read() {
        let parsed = Args::parse(
            [
                "--manifest-path",
                "g/Cargo.toml",
                "--out",
                "o",
                "--smoke",
                "--no-browser",
                "--page",
                "g/web/index.html",
                "--target-dir",
                "t",
            ]
            .map(String::from)
            .to_vec(),
        )
        .unwrap();
        assert_eq!(parsed.page, Some(PathBuf::from("g/web/index.html")));
        assert_eq!(parsed.target_dir, Some(PathBuf::from("t")));
        let fixture =
            Args::parse(["--smoke", "--page", "p.html"].map(String::from).to_vec()).unwrap();
        assert!(fixture.fixture);
        assert_eq!(fixture.page, Some(PathBuf::from("p.html")));
        assert!(Args::parse(["--smoke", "--page"].map(String::from).to_vec()).is_err());
    }
}
