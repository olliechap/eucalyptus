//! A game's web release for a static host (PKG-24): the folder `xtask web` wrote, made ready to
//! upload. The wasm is shrunk by binaryen's `wasm-opt -Oz` when it is installed; the module, the
//! wasm and the content package get their content hash in their names, so a host may cache them
//! for a year while the page itself is revalidated; every file gets a precompressed `.br` and
//! `.gz` beside it; `_headers` gives the cache rules to hosts that read one; the notices ship
//! beside the game; and the wasm must fit `package.web_max_wasm_mb`. The same site gives the same
//! release bytes. Nothing is downloaded.
//!
//! The page finds the renamed files without any server code: `index.html` imports the hashed
//! module, the module's default wasm path names the hashed wasm, and the page names the hashed
//! package in `<meta name="euc-content">`, which the browser client fetches
//! (`euc_client::content_source`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use crate::content_key::the_content_key;
use crate::notices::{Notices, NOTICES_JSON_FILE, NOTICES_TEXT_FILE};
use crate::{PackageError, PublicKey};

/// The page. It keeps its name: it is the folder's entry point, and a host revalidates it.
pub const PAGE_FILE: &str = "index.html";
/// The cache rules for hosts that read one (Netlify, Cloudflare Pages).
pub const HEADERS_FILE: &str = "_headers";
/// The `<meta name>` under which the page names its content package for the browser client.
pub const CONTENT_META: &str = "euc-content";
/// The wasm-bindgen module `xtask web` writes.
pub const MODULE_FILE: &str = "game.js";
/// The wasm `xtask web` writes.
pub const WASM_FILE: &str = "game_bg.wasm";
/// The cook's package `xtask web --content` copies beside the page.
pub const CONTENT_FILE: &str = "content.mpak";
/// The `web-client-etc2` cook's package `xtask web --content-etc2` copies beside the page, for
/// adapters without BC (APIPE-50b).
pub const CONTENT_ETC2_FILE: &str = "content-etc2.mpak";
/// The `<meta name>` under which a page with more than one package lists them in order of
/// preference, each with the WebGPU features it needs (APIPE-50 C8): entries separated by `;`,
/// each a URL then its features separated by spaces. The browser client takes the first entry
/// whose features the adapter has; the last needs none.
pub const CONTENT_VARIANTS_META: &str = "euc-content-variants";
/// The `<meta name>` under which the page pins each package it names (IO-24): entries separated
/// by `;`, each a package URL exactly as the page names it, then its
/// [`euc_io::package::PackageDigest`] in 64 lowercase hex digits. The browser client
/// (`euc_client::CONTENT_DIGESTS_META`, the same literal) refuses a package whose digest is not
/// the page's, on every route, with no fallback.
pub const CONTENT_DIGESTS_META: &str = "euc-content-digests";
/// wasm-bindgen's folder of inline JavaScript, imported by the module by relative path.
pub const SNIPPETS_DIR: &str = "snippets";
/// The program `pack_web` runs for `wasm-opt`, unless this variable names another.
pub const WASM_OPT_ENV: &str = "EUC_WASM_OPT";

/// The oldest binaryen whose `wasm-opt -Oz` output of a wasm-bindgen 0.2.130 module still starts
/// in Chromium (PKG-27): the packaged smoke passes with binaryen 110, 111, 112, 116 and 123, and
/// with 108 and 109 the page fails in `__wbindgen_init_externref_table`. An older `wasm-opt` is
/// not run, and the report says so.
pub const WASM_OPT_MIN_VERSION: u32 = 110;

/// The wasm features Rust 1.99 turns on for `wasm32-unknown-unknown`, which `wasm-opt` must
/// accept in its input and may keep in its output.
pub const WASM_OPT_FEATURES: &[&str] = &[
    "--enable-bulk-memory",
    "--enable-multivalue",
    "--enable-mutable-globals",
    "--enable-nontrapping-float-to-int",
    "--enable-reference-types",
    "--enable-sign-ext",
];

/// A year, in seconds: how long a host may cache a content-hashed file.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// One MB of `package.web_max_wasm_mb`.
const MB: u64 = 1_000_000;
/// Brotli's quality and window (log2 bytes): the most compression, a window every browser reads.
const BROTLI_QUALITY: i32 = 11;
const BROTLI_WINDOW: i32 = 22;
/// miniz_oxide's strongest deflate level.
const DEFLATE_LEVEL: u8 = 10;
/// Magic, deflate, no flags, time 0, "maximum compression", OS unknown.
const GZIP_HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 255];

/// What the size report's line about the content's signature starts with (IO-37); `xtask web
/// --key --package` reads it.
pub const CONTENT_SIGNATURE: &str = "content signature: ";

/// Whether `pack_web` runs `wasm-opt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmOpt {
    /// Run it when it is installed; say so when it is not.
    Auto,
    /// Do not run it.
    Skip,
}

/// What became of the `wasm-opt` step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WasmOptOutcome {
    /// It ran; the sizes are of the wasm before and after.
    Ran {
        version: String,
        before: u64,
        after: u64,
    },
    /// No `wasm-opt` could be started; the wasm is as wasm-bindgen wrote it.
    NotInstalled,
    /// The `wasm-opt` found is older than [`WASM_OPT_MIN_VERSION`] (or its version could not be
    /// read), so it was not run; the wasm is as wasm-bindgen wrote it.
    TooOld { version: String },
    /// It was turned off.
    Skipped,
}

/// What to pack.
#[derive(Clone, Debug)]
pub struct WebPackRequest {
    /// The folder `xtask web` wrote.
    pub site: PathBuf,
    /// `package.web_max_wasm_mb`.
    pub max_wasm_mb: u32,
    pub wasm_opt: WasmOpt,
    pub notices: Notices,
}

/// One file of the release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebFile {
    /// Its path in the release, `/`-separated.
    pub path: String,
    /// The site file it came from, or the generated file's own name.
    pub from: String,
    pub bytes: u64,
    /// The `.br` beside it; `None` when brotli did not make it smaller, so none was written.
    pub brotli: Option<u64>,
    /// The `.gz` beside it, likewise.
    pub gzip: Option<u64>,
    /// Content-hashed: a host may cache it for a year.
    pub immutable: bool,
}

/// A content package the release ships and its page pins (IO-24).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebPackage {
    /// Its path in the release, as the page names it.
    pub path: String,
    /// What the page's `euc-content-digests` meta pins it to.
    pub digest: euc_io::package::PackageDigest,
    pub build_id: u128,
}

/// A written release and its size report.
#[derive(Clone, Debug)]
pub struct WebRelease {
    pub dir: PathBuf,
    /// Sorted by path; the `.br` and `.gz` files are in their file's row.
    pub files: Vec<WebFile>,
    /// The packages the page pins, BC first, then ETC2.
    pub packages: Vec<WebPackage>,
    /// The id of the content key the release's wasm carries, which signed every package it ships
    /// (IO-37). `None`: the game does not check its content's signature.
    pub content_key: Option<String>,
    pub wasm_opt: WasmOptOutcome,
    /// The release's wasm, after `wasm-opt`.
    pub wasm_bytes: u64,
    /// `package.web_max_wasm_mb` in bytes.
    pub max_wasm_bytes: u64,
}

impl WebRelease {
    /// The size report: each file with its compressed sizes, the `wasm-opt` step, the wasm
    /// against its limit and the download.
    pub fn report(&self) -> String {
        let kib = |bytes: u64| format!("{:.1} KiB", bytes as f64 / 1024.0);
        let mut out = format!("web release: {}\n", self.dir.display());
        let width = self.files.iter().map(|f| f.path.len()).max().unwrap_or(0);
        for file in &self.files {
            let packed = |size: Option<u64>| size.map_or_else(|| "-".to_string(), kib);
            out.push_str(&format!(
                "  {:<width$}  {:>12}  br {:>12}  gz {:>12}{}\n",
                file.path,
                kib(file.bytes),
                packed(file.brotli),
                packed(file.gzip),
                if file.immutable { "  (hashed)" } else { "" },
            ));
        }
        out.push_str(&match &self.wasm_opt {
            WasmOptOutcome::Ran {
                version,
                before,
                after,
            } => format!(
                "wasm-opt -Oz ({version}): {} -> {}\n",
                kib(*before),
                kib(*after)
            ),
            WasmOptOutcome::NotInstalled => format!(
                "wasm-opt: not installed, so the wasm is as wasm-bindgen wrote it. binaryen's \
                 wasm-opt -Oz shrinks it further: install binaryen and put wasm-opt on PATH, or \
                 name it in {WASM_OPT_ENV}\n"
            ),
            WasmOptOutcome::TooOld { version } => {
                let found = match wasm_opt_version(version) {
                    Some(_) => format!("the one found ({version}) is older than"),
                    None => format!(
                        "the version of the one found ({version}) could not be read as at least"
                    ),
                };
                format!(
                    "wasm-opt: not run, since {found} binaryen {WASM_OPT_MIN_VERSION}, whose \
                     output is the oldest known to start; the wasm is as wasm-bindgen wrote it. \
                     Install binaryen {WASM_OPT_MIN_VERSION} or newer, or name it in \
                     {WASM_OPT_ENV}\n"
                )
            }
            WasmOptOutcome::Skipped => "wasm-opt: skipped (--no-wasm-opt)\n".to_string(),
        });
        for package in &self.packages {
            out.push_str(&format!(
                "pins {}: digest {} (build {:032x})\n",
                package.path, package.digest, package.build_id
            ));
        }
        match &self.content_key {
            Some(key) => out.push_str(&format!("{CONTENT_SIGNATURE}checked with key {key}\n")),
            None if self.packages.is_empty() => {}
            None => out.push_str(&format!(
                "{CONTENT_SIGNATURE}not checked (built without --key)\n"
            )),
        }
        out.push_str(&format!(
            "wasm: {:.2} MB of {} MB (package.web_max_wasm_mb)\n",
            self.wasm_bytes as f64 / MB as f64,
            self.max_wasm_bytes / MB
        ));
        // What the page loads: not the notices.
        let total = |pick: fn(&WebFile) -> u64| {
            self.files
                .iter()
                .filter(|f| f.path != NOTICES_TEXT_FILE && f.path != NOTICES_JSON_FILE)
                .map(pick)
                .sum::<u64>()
        };
        out.push_str(&format!(
            "download (the page, module, wasm and package): {} with brotli, {} with gzip, {} uncompressed\n",
            kib(total(|f| f.brotli.unwrap_or(f.bytes))),
            kib(total(|f| f.gzip.unwrap_or(f.bytes))),
            kib(total(|f| f.bytes)),
        ));
        out
    }
}

/// `name` with the first 16 hex digits of the blake3 of `bytes` before its extension:
/// `game.js` becomes `game.<hash>.js`.
pub fn hashed_name(name: &str, bytes: &[u8]) -> String {
    let hash = blake3::hash(bytes).to_hex();
    let hash = &hash.as_str()[..16];
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}.{hash}.{ext}"),
        _ => format!("{name}.{hash}"),
    }
}

/// Fails when the wasm is over `max_mb` MB (1 MB is 1,000,000 bytes).
pub fn check_wasm_size(bytes: u64, max_mb: u32) -> Result<(), PackageError> {
    let max = u64::from(max_mb) * MB;
    if bytes > max {
        return Err(PackageError::Invalid(format!(
            "the web build's wasm is {:.2} MB ({bytes} bytes), over package.web_max_wasm_mb, \
             {max_mb} MB: make it smaller (wasm-opt, fewer features, no importers in the client) \
             or raise the setting",
            bytes as f64 / MB as f64
        )));
    }
    Ok(())
}

/// `bytes` as a gzip file: one deflate stream at the strongest level, and a header with no
/// time, no name and an unknown OS, so the same bytes give the same file anywhere.
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let deflated = miniz_oxide::deflate::compress_to_vec(bytes, DEFLATE_LEVEL);
    let mut out = Vec::with_capacity(deflated.len() + 18);
    out.extend_from_slice(&GZIP_HEADER);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&crc32(bytes).to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out
}

/// `bytes` compressed by brotli at quality 11 with a 4 MiB window.
pub fn brotli(bytes: &[u8]) -> Vec<u8> {
    let params = brotli::enc::BrotliEncoderParams {
        quality: BROTLI_QUALITY,
        lgwin: BROTLI_WINDOW,
        size_hint: bytes.len(),
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut input = bytes;
    // Reading a slice and writing a Vec cannot fail.
    let _ = brotli::BrotliCompress(&mut input, &mut out, &params);
    out
}

/// What [`brotli`] (`br`) or [`gzip`] packed into `packed`, at most `len` bytes and one more;
/// `None` when it does not read as what they write.
pub(crate) fn unpack(packed: &[u8], br: bool, len: usize) -> Option<Vec<u8>> {
    if br {
        let mut out = Vec::with_capacity(len);
        brotli::Decompressor::new(packed, 4096)
            .take(len as u64 + 1)
            .read_to_end(&mut out)
            .ok()?;
        return Some(out);
    }
    let end = packed.len().checked_sub(8)?;
    let deflated = packed.get(..end)?.strip_prefix(&GZIP_HEADER)?;
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(deflated, len).ok()?;
    let trailer = [crc32(&out).to_le_bytes(), (out.len() as u32).to_le_bytes()].concat();
    (packed[end..] == trailer).then_some(out)
}

/// The CRC-32 (IEEE) gzip's trailer holds.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 != 0 {
                    0xedb8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    !bytes.iter().fold(!0u32, |crc, &byte| {
        TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8)
    })
}

/// Writes the release of `request.site` into `out`, which must not exist yet. It is staged in a
/// sibling `.part` folder and renamed, so a failed pack leaves nothing behind.
pub fn pack_web(request: &WebPackRequest, out: &Path) -> Result<WebRelease, PackageError> {
    let program = std::env::var_os(WASM_OPT_ENV).unwrap_or_else(|| "wasm-opt".into());
    pack_web_with(request, out, &program)
}

fn pack_web_with(
    request: &WebPackRequest,
    out: &Path,
    wasm_opt: &std::ffi::OsStr,
) -> Result<WebRelease, PackageError> {
    if out.exists() {
        return Err(PackageError::Invalid(format!(
            "{} already exists; remove it or pick another --out",
            out.display()
        )));
    }
    let part = crate::sibling(out, ".part");
    if part.exists() {
        return Err(PackageError::Invalid(format!(
            "{} is left from a failed pack; remove it",
            part.display()
        )));
    }
    let site = read_site(&request.site)?;
    let read = |name: &str| site.get(name).cloned();
    let page = read(PAGE_FILE).ok_or_else(|| missing(&request.site, PAGE_FILE))?;
    let module = read(MODULE_FILE).ok_or_else(|| missing(&request.site, MODULE_FILE))?;
    let wasm = read(WASM_FILE).ok_or_else(|| missing(&request.site, WASM_FILE))?;
    let content = read(CONTENT_FILE);
    let content_etc2 = read(CONTENT_ETC2_FILE);
    if content_etc2.is_some() && content.is_none() {
        return Err(PackageError::Invalid(format!(
            "{} has {CONTENT_ETC2_FILE} without {CONTENT_FILE}: the BC package is the fallback \
             every adapter can load",
            request.site.display()
        )));
    }

    // Every package the page will pin is checked whole before anything is written: a release
    // never pins a package without leaves or with a corrupt block (IO-24).
    let content_pin = content
        .as_ref()
        .map(|bytes| pin_package(CONTENT_FILE, bytes))
        .transpose()?;
    let etc2_pin = content_etc2
        .as_ref()
        .map(|bytes| pin_package(CONTENT_ETC2_FILE, bytes))
        .transpose()?;

    let (wasm, wasm_opt) = match request.wasm_opt {
        WasmOpt::Skip => (wasm, WasmOptOutcome::Skipped),
        WasmOpt::Auto => optimise_wasm(wasm_opt, wasm)?,
    };
    check_wasm_size(wasm.len() as u64, request.max_wasm_mb)?;

    // The key the shipped wasm trusts, read from its final bytes: every package must be signed
    // with it, or the page would refuse to start (IO-37).
    let content_key = the_content_key(WASM_FILE, &wasm)?;
    if let Some(key) = &content_key {
        for (name, bytes) in [(CONTENT_FILE, &content), (CONTENT_ETC2_FILE, &content_etc2)] {
            if let Some(bytes) = bytes {
                check_signed(name, bytes, key)?;
            }
        }
    }

    // The wasm first, then the module that names it, then the page that names both.
    let wasm_bytes = wasm.len() as u64;
    let wasm_name = hashed_name(WASM_FILE, &wasm);
    let module = replace_once(
        &module,
        MODULE_FILE,
        &format!("'{WASM_FILE}'"),
        &format!("'{wasm_name}'"),
    )?;
    let module_name = hashed_name(MODULE_FILE, module.as_bytes());
    // A page `xtask web` wrote pins its packages by their names beside it; the release names
    // them by their hashed names and pins those instead.
    let page = strip_meta(&page, PAGE_FILE, CONTENT_DIGESTS_META)?;
    let mut page = replace_once(
        page.as_bytes(),
        PAGE_FILE,
        &format!("\"./{MODULE_FILE}\""),
        &format!("\"./{module_name}\""),
    )?;
    let content_name = content
        .as_ref()
        .map(|bytes| hashed_name(CONTENT_FILE, bytes));
    if let Some(name) = &content_name {
        page = replace_once(
            page.as_bytes(),
            PAGE_FILE,
            "</head>",
            &format!("<meta name=\"{CONTENT_META}\" content=\"{name}\">\n</head>"),
        )?;
    }
    let etc2_name = content_etc2
        .as_ref()
        .map(|bytes| hashed_name(CONTENT_ETC2_FILE, bytes));
    if let (Some(bc), Some(etc2)) = (&content_name, &etc2_name) {
        page = replace_once(
            page.as_bytes(),
            PAGE_FILE,
            "</head>",
            &format!(
                "<meta name=\"{CONTENT_VARIANTS_META}\" content=\"{}\">\n</head>",
                content_variants(bc, etc2)
            ),
        )?;
    }

    let mut packages = Vec::new();
    for (name, pin) in [(&content_name, content_pin), (&etc2_name, etc2_pin)] {
        if let (Some(path), Some((digest, build_id))) = (name, pin) {
            packages.push(WebPackage {
                path: path.clone(),
                digest,
                build_id,
            });
        }
    }
    if !packages.is_empty() {
        let entries: Vec<String> = packages
            .iter()
            .map(|p| format!("{} {}", p.path, p.digest))
            .collect();
        page = replace_once(
            page.as_bytes(),
            PAGE_FILE,
            "</head>",
            &format!(
                "<meta name=\"{CONTENT_DIGESTS_META}\" content=\"{}\">\n</head>",
                entries.join("; ")
            ),
        )?;
    }

    // (release path, site path, bytes, hashed)
    let mut files: Vec<(String, String, Vec<u8>, bool)> = vec![
        (PAGE_FILE.into(), PAGE_FILE.into(), page.into_bytes(), false),
        (module_name, MODULE_FILE.into(), module.into_bytes(), true),
        (wasm_name, WASM_FILE.into(), wasm, true),
        (
            NOTICES_TEXT_FILE.into(),
            NOTICES_TEXT_FILE.into(),
            request.notices.to_text().into_bytes(),
            false,
        ),
        (
            NOTICES_JSON_FILE.into(),
            NOTICES_JSON_FILE.into(),
            request.notices.to_json()?.into_bytes(),
            false,
        ),
    ];
    if let (Some(name), Some(bytes)) = (content_name, content) {
        files.push((name, CONTENT_FILE.into(), bytes, true));
    }
    if let (Some(name), Some(bytes)) = (etc2_name, content_etc2) {
        files.push((name, CONTENT_ETC2_FILE.into(), bytes, true));
    }
    for (path, bytes) in &site {
        if path.starts_with(&format!("{SNIPPETS_DIR}/")) {
            files.push((path.clone(), path.clone(), bytes.clone(), false));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut written = Vec::with_capacity(files.len());
    let mut outputs: Vec<(String, Vec<u8>)> = Vec::new();
    for (path, from, bytes, immutable) in files {
        let br = brotli(&bytes);
        let gz = gzip(&bytes);
        let smaller = |packed: &Vec<u8>| packed.len() < bytes.len();
        let brotli = smaller(&br).then_some(br.len() as u64);
        let gzip = smaller(&gz).then_some(gz.len() as u64);
        if brotli.is_some() {
            outputs.push((format!("{path}.br"), br));
        }
        if gzip.is_some() {
            outputs.push((format!("{path}.gz"), gz));
        }
        written.push(WebFile {
            path: path.clone(),
            from,
            bytes: bytes.len() as u64,
            brotli,
            gzip,
            immutable,
        });
        outputs.push((path, bytes));
    }
    outputs.push((HEADERS_FILE.into(), headers_file(&written).into_bytes()));

    let staged = (|| {
        for (path, bytes) in &outputs {
            let file = part.join(path);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
            }
            std::fs::write(&file, bytes).map_err(|err| PackageError::io(&file, err))?;
        }
        std::fs::rename(&part, out).map_err(|err| PackageError::io(out, err))
    })();
    if let Err(err) = staged {
        let _ = std::fs::remove_dir_all(&part);
        return Err(err);
    }
    Ok(WebRelease {
        dir: out.to_path_buf(),
        files: written,
        packages,
        content_key: content_key.map(|key| key.key_id()),
        wasm_opt,
        wasm_bytes,
        max_wasm_bytes: u64::from(request.max_wasm_mb) * MB,
    })
}

/// The digest and build id of the package `name` from the site (IO-24), after checking it
/// whole: it must open, carry the block hash table (or no pin pins its blocks) and pass
/// `verify_all`.
fn pin_package(
    name: &str,
    bytes: &[u8],
) -> Result<(euc_io::package::PackageDigest, u128), PackageError> {
    let reader = euc_io::PackageReader::from_bytes(name, bytes.to_vec(), euc_io::VerifyMode::Never)
        .map_err(|err| {
            PackageError::Invalid(format!(
                "{name} does not open as a package, so the release cannot pin it: {err}"
            ))
        })?;
    if reader.block_leaves().is_none() {
        return Err(PackageError::Invalid(format!(
            "{name} has no block hash table, so the release cannot pin it: re-cook it for web-client"
        )));
    }
    let check = reader
        .verify_all()
        .map_err(|err| PackageError::Invalid(format!("{name}: {err}")))?;
    if !check.ok() {
        return Err(PackageError::Invalid(format!(
            "{name} has blocks that do not match its hashes (blocks {:?}), so the release does \
             not pin it: re-cook it",
            check.bad_blocks
        )));
    }
    let digest = reader
        .digest()
        .map_err(|err| PackageError::Invalid(format!("{name}: {err}")))?;
    Ok((digest, reader.header().build_id))
}

/// The package `name` mounts verified with `key`, as the page will mount it (IO-37).
fn check_signed(name: &str, bytes: &[u8], key: &PublicKey) -> Result<(), PackageError> {
    let refused = |err: euc_io::IoError| {
        PackageError::Invalid(format!(
            "the game would refuse its content: {err}. Sign the package with the key the game was \
             built with (`xtask web --key`)"
        ))
    };
    let key = euc_io::VerifyingKey::from_bytes(*key.as_bytes()).map_err(refused)?;
    euc_io::Vfs::new()
        .mount_package_bytes_verified(name, bytes.into(), &key)
        .map(|_| ())
        .map_err(refused)
}

/// `text` without its `<meta name="name" ...>` tags and the line break after each.
fn strip_meta(text: &[u8], file: &str, name: &str) -> Result<String, PackageError> {
    let text =
        std::str::from_utf8(text).map_err(|err| PackageError::format(file.to_string(), err))?;
    let tag = format!("<meta name=\"{name}\"");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&tag) {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('>') else {
            return Err(PackageError::format(
                file.to_string(),
                format!("its {name} meta does not end"),
            ));
        };
        rest = &rest[at + end + 1..];
        rest = rest.strip_prefix('\n').unwrap_or(rest);
    }
    out.push_str(rest);
    Ok(out)
}

/// The page's ordered package list (APIPE-50 C8): BC where the adapter has it, ETC2 where it
/// has that, else the BC package decoded on the CPU. A later `web-client-astc` is one more
/// entry ahead of ETC2.
pub fn content_variants(bc: &str, etc2: &str) -> String {
    format!("{bc} texture-compression-bc; {etc2} texture-compression-etc2; {bc}")
}

fn missing(site: &Path, name: &str) -> PackageError {
    PackageError::MissingFile(format!(
        "{} (the folder `xtask web` writes holds {PAGE_FILE}, {MODULE_FILE} and {WASM_FILE})",
        site.join(name).display()
    ))
}

/// The site's files by `/`-separated path. Only what `xtask web` writes may be there: the page,
/// the module, the wasm, the package and wasm-bindgen's snippets. Anything else, or a link, is
/// refused, so a wrong folder never ships stray files.
fn read_site(site: &Path) -> Result<BTreeMap<String, Vec<u8>>, PackageError> {
    let mut files = BTreeMap::new();
    let mut folders = vec![(site.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = folders.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|err| PackageError::io(&dir, err))?;
        for entry in entries {
            let entry = entry.map_err(|err| PackageError::io(&dir, err))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = format!("{prefix}{name}");
            let kind = entry
                .file_type()
                .map_err(|err| PackageError::io(&path, err))?;
            let top_level = [
                PAGE_FILE,
                MODULE_FILE,
                WASM_FILE,
                CONTENT_FILE,
                CONTENT_ETC2_FILE,
            ];
            let allowed = rel.starts_with(&format!("{SNIPPETS_DIR}/"))
                || (prefix.is_empty()
                    && (top_level.contains(&rel.as_str()) || rel == SNIPPETS_DIR));
            if kind.is_symlink() || !allowed {
                return Err(PackageError::UnexpectedFile(format!(
                    "{} (a web build's folder holds only {PAGE_FILE}, {MODULE_FILE}, {WASM_FILE}, \
                     {CONTENT_FILE}, {CONTENT_ETC2_FILE} and {SNIPPETS_DIR}/, without links: \
                     build it with `xtask web`)",
                    path.display()
                )));
            }
            if kind.is_dir() {
                folders.push((path, format!("{rel}/")));
            } else {
                let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
                files.insert(rel, bytes);
            }
        }
    }
    Ok(files)
}

/// `text` with its one `from` replaced by `to`. None, or more than one, means the file is not
/// the shape this rewrite knows, so the pack fails rather than guess.
fn replace_once(text: &[u8], file: &str, from: &str, to: &str) -> Result<String, PackageError> {
    let text =
        std::str::from_utf8(text).map_err(|err| PackageError::format(file.to_string(), err))?;
    let count = text.matches(from).count();
    if count != 1 {
        return Err(PackageError::format(
            file.to_string(),
            format!(
                "it names {from} {count} times, not once; the web release renames it, so the \
                 file must be the one `xtask web` writes"
            ),
        ));
    }
    Ok(text.replacen(from, to, 1))
}

/// Runs `program -Oz` on `wasm` when it can be started and is binaryen
/// [`WASM_OPT_MIN_VERSION`] or newer, keeping its output when it is a wasm module no larger than
/// the input.
fn optimise_wasm(
    program: &std::ffi::OsStr,
    wasm: Vec<u8>,
) -> Result<(Vec<u8>, WasmOptOutcome), PackageError> {
    let version = match std::process::Command::new(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        _ => return Ok((wasm, WasmOptOutcome::NotInstalled)),
    };
    if !wasm_opt_version(&version).is_some_and(|found| found >= WASM_OPT_MIN_VERSION) {
        return Ok((wasm, WasmOptOutcome::TooOld { version }));
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("euc-wasm-opt-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| PackageError::io(&dir, err))?;
    let result = (|| {
        let input = dir.join("in.wasm");
        let output = dir.join("out.wasm");
        std::fs::File::create(&input)
            .and_then(|mut file| file.write_all(&wasm))
            .map_err(|err| PackageError::io(&input, err))?;
        let mut args: Vec<OsString> = vec!["-Oz".into()];
        args.extend(WASM_OPT_FEATURES.iter().map(OsString::from));
        args.extend([input.into_os_string(), "-o".into(), output.clone().into()]);
        crate::tool::run(program, &args, None)?;
        std::fs::read(&output).map_err(|err| PackageError::io(&output, err))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    let optimised = result?;
    if !optimised.starts_with(b"\0asm") {
        return Err(PackageError::Tool {
            tool: "wasm-opt".into(),
            message: "its output is not a wasm module".into(),
        });
    }
    let before = wasm.len() as u64;
    let kept = if optimised.len() <= wasm.len() {
        optimised
    } else {
        wasm
    };
    let after = kept.len() as u64;
    Ok((
        kept,
        WasmOptOutcome::Ran {
            version,
            before,
            after,
        },
    ))
}

/// binaryen's release number from `wasm-opt --version`, which prints
/// "wasm-opt version 123 (version_123)".
fn wasm_opt_version(text: &str) -> Option<u32> {
    let rest = &text[text.find("version ")? + "version ".len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The `_headers` file: the page revalidated, each content-hashed file cached for a year, the
/// wasm served as `application/wasm`.
fn headers_file(files: &[WebFile]) -> String {
    let mut out = String::from(
        "# Cache rules for static hosts that read a _headers file (Netlify, Cloudflare Pages);\n\
         # other hosts ignore it. Paths assume this folder is the site's root.\n\
         # Hashed names change when their bytes do, so they may be cached for a year; the page\n\
         # and the notices are revalidated. The .br and .gz files beside each file are served\n\
         # only by a host set up for them (nginx gzip_static and brotli_static, Caddy's\n\
         # precompressed); a host that compresses by itself ignores them.\n\
         /\n  Cache-Control: no-cache\n",
    );
    for file in files {
        out.push_str(&format!("/{}\n", file.path));
        let cache = if file.immutable {
            IMMUTABLE
        } else {
            "no-cache"
        };
        out.push_str(&format!("  Cache-Control: {cache}\n"));
        if file.path.ends_with(".wasm") {
            out.push_str("  Content-Type: application/wasm\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<!doctype html>\n<html>\n<head>\n<title>T</title>\n</head>\n<body>\n\
                        <script type=\"module\">\nimport init from \"./game.js\";\ninit();\n</script>\n\
                        </body>\n</html>\n";
    const MODULE: &str = "export default async function init(module_or_path) {\n\
                          if (typeof module_or_path === 'undefined') {\n\
                          module_or_path = new URL('game_bg.wasm', import.meta.url);\n}\n}\n";

    fn temp(name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("euc-package-web-{}-{name}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A folder as `xtask web` writes it, with a wasm of `wasm_len` bytes.
    fn site(name: &str, wasm_len: usize, content: bool) -> PathBuf {
        let dir = temp(name);
        std::fs::create_dir_all(dir.join("snippets/euc-1234")).unwrap();
        std::fs::write(dir.join(PAGE_FILE), PAGE).unwrap();
        std::fs::write(dir.join(MODULE_FILE), MODULE).unwrap();
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        wasm.extend((0..wasm_len.saturating_sub(8)).map(|i| (i % 7) as u8));
        std::fs::write(dir.join(WASM_FILE), wasm).unwrap();
        if content {
            std::fs::write(dir.join(CONTENT_FILE), mpak(7, true)).unwrap();
        }
        std::fs::write(
            dir.join("snippets/euc-1234/inline0.js"),
            "export function f() {}\n",
        )
        .unwrap();
        dir
    }

    /// A package as a `web-client` cook writes one (IO-24): range chunks and, with `leaves`, the
    /// block hash table, its contents and build id from `build`.
    fn mpak(build: u128, leaves: bool) -> Vec<u8> {
        let mut writer = euc_io::PackageWriter::new(build, 0);
        writer
            .set_range_chunk(euc_io::package::MIN_RANGE_CHUNK)
            .unwrap();
        writer.set_zstd_level(3).unwrap();
        writer.set_block_leaves(leaves);
        writer
            .add(euc_io::PackageAsset {
                id: euc_asset_db::AssetId::from_path("a.bin"),
                type_name: "euc.data".into(),
                path: Some("a.bin".into()),
                locality: 0,
                levels: vec![(0..100_000u32)
                    .map(|n| (n % 251) as u8 ^ build as u8)
                    .collect()],
            })
            .unwrap();
        writer.finish().unwrap()
    }

    /// The digest a reader of `bytes` gives.
    fn digest_of(bytes: &[u8]) -> euc_io::package::PackageDigest {
        euc_io::PackageReader::from_bytes("d", bytes.to_vec(), euc_io::VerifyMode::Never)
            .unwrap()
            .digest()
            .unwrap()
    }

    fn request(site: PathBuf, max_wasm_mb: u32) -> WebPackRequest {
        WebPackRequest {
            site,
            max_wasm_mb,
            wasm_opt: WasmOpt::Skip,
            notices: Notices::new("game", Vec::new(), Vec::new()).unwrap(),
        }
    }

    fn files_of(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for rel in crate::verify::files_under(dir).unwrap() {
            out.insert(rel.clone(), std::fs::read(dir.join(&rel)).unwrap());
        }
        out
    }

    #[test]
    fn a_hashed_name_puts_the_content_hash_before_the_extension() {
        let name = hashed_name("game_bg.wasm", b"abc");
        let hex = blake3::hash(b"abc").to_hex();
        let hash = &hex.as_str()[..16];
        assert_eq!(name, format!("game_bg.{hash}.wasm"));
        assert_ne!(hashed_name("game.js", b"a"), hashed_name("game.js", b"b"));
        assert_eq!(hashed_name("README", b"abc"), format!("README.{hash}"));
    }

    #[test]
    fn the_page_imports_the_hashed_module_and_names_the_hashed_package() {
        let site = site("page", 64, true);
        let out = temp("page-out");
        let release = pack_web(&request(site.clone(), 16), &out).unwrap();
        let files = files_of(&out);
        let module = release
            .files
            .iter()
            .find(|f| f.from == MODULE_FILE)
            .unwrap();
        let content = release
            .files
            .iter()
            .find(|f| f.from == CONTENT_FILE)
            .unwrap();
        assert!(module.immutable && content.immutable);
        assert_eq!(
            content.path,
            hashed_name(
                CONTENT_FILE,
                &std::fs::read(site.join(CONTENT_FILE)).unwrap()
            )
        );
        let page = String::from_utf8(files[PAGE_FILE].clone()).unwrap();
        assert!(
            page.contains(&format!("import init from \"./{}\";", module.path)),
            "{page}"
        );
        assert!(
            page.contains(&format!(
                "<meta name=\"euc-content\" content=\"{}\">\n<meta name=\"{CONTENT_DIGESTS_META}\"",
                content.path
            )),
            "{page}"
        );
        assert!(!page.contains("\"./game.js\""), "{page}");
        // The module's name is the hash of the module as shipped.
        assert_eq!(module.path, hashed_name(MODULE_FILE, &files[&module.path]));
        // The page, the notices and the snippets keep their names; nothing unhashed is left.
        for name in [
            PAGE_FILE,
            NOTICES_TEXT_FILE,
            NOTICES_JSON_FILE,
            "snippets/euc-1234/inline0.js",
            HEADERS_FILE,
        ] {
            assert!(files.contains_key(name), "{name}");
        }
        for name in [MODULE_FILE, WASM_FILE, CONTENT_FILE] {
            assert!(!files.contains_key(name), "{name}");
        }
        assert!(
            !page.contains(CONTENT_VARIANTS_META),
            "one package lists no variants"
        );
        // Without a package the page names none.
        let site = self::site("page-bare", 64, false);
        let out = temp("page-bare-out");
        pack_web(&request(site, 16), &out).unwrap();
        let page = std::fs::read_to_string(out.join(PAGE_FILE)).unwrap();
        assert!(!page.contains(CONTENT_META), "{page}");
    }

    /// APIPE-50b: with the ETC2 package beside the BC one, both ship hashed and the page lists
    /// them in order of preference; an ETC2 package without the BC fallback is refused.
    #[test]
    fn an_etc2_package_is_listed_after_bc_with_bc_as_the_fallback() {
        let site = site("variants", 64, true);
        let etc2_bytes = mpak(9, true);
        std::fs::write(site.join(CONTENT_ETC2_FILE), &etc2_bytes).unwrap();
        let out = temp("variants-out");
        let release = pack_web(&request(site.clone(), 16), &out).unwrap();
        let path = |from: &str| {
            release
                .files
                .iter()
                .find(|f| f.from == from)
                .unwrap()
                .path
                .clone()
        };
        let (bc, etc2) = (path(CONTENT_FILE), path(CONTENT_ETC2_FILE));
        assert_eq!(etc2, hashed_name(CONTENT_ETC2_FILE, &etc2_bytes));
        let page = std::fs::read_to_string(out.join(PAGE_FILE)).unwrap();
        assert!(
            page.contains(&format!(
                "<meta name=\"{CONTENT_VARIANTS_META}\" content=\"{bc} texture-compression-bc; \
             {etc2} texture-compression-etc2; {bc}\">"
            )),
            "{page}"
        );
        assert!(page.contains(&format!("<meta name=\"{CONTENT_META}\" content=\"{bc}\">")));
        let site = self::site("variants-alone", 64, false);
        std::fs::write(site.join(CONTENT_ETC2_FILE), mpak(9, true)).unwrap();
        let err = pack_web(&request(site, 16), &temp("variants-alone-out")).unwrap_err();
        assert!(err.to_string().contains("fallback"), "{err}");
    }

    /// IO-24: the page pins every package it names with the digest a reader of the released
    /// file gives, one entry a URL; the report lists each digest and build id. A cook-shaped
    /// package and its signed release pin alike, since signing leaves the digest as it was.
    #[test]
    fn the_page_pins_each_package_it_ships() {
        // One package.
        let site = site("pins", 64, true);
        let out = temp("pins-out");
        let release = pack_web(&request(site.clone(), 16), &out).unwrap();
        let page = std::fs::read_to_string(out.join(PAGE_FILE)).unwrap();
        assert_eq!(release.packages.len(), 1);
        let bc = &release.packages[0];
        let shipped = std::fs::read(out.join(&bc.path)).unwrap();
        assert_eq!(bc.digest, digest_of(&shipped));
        assert_eq!(bc.digest, digest_of(&mpak(7, true)), "the cook's package");
        assert_eq!(bc.build_id, 7);
        assert!(
            page.contains(&format!(
                "<meta name=\"{CONTENT_DIGESTS_META}\" content=\"{} {}\">\n</head>",
                bc.path, bc.digest
            )),
            "{page}"
        );
        let report = release.report();
        assert!(
            report.contains(&format!(
                "pins {}: digest {} (build {:032x})",
                bc.path, bc.digest, 7
            )),
            "{report}"
        );

        // BC and ETC2: each URL once, though the variants list BC twice.
        let site = self::site("pins-variants", 64, true);
        std::fs::write(site.join(CONTENT_ETC2_FILE), mpak(9, true)).unwrap();
        // A digests meta `xtask web` wrote for the dev names is replaced.
        let dev_page = PAGE.replace(
            "</head>",
            &format!(
                "<meta name=\"{CONTENT_DIGESTS_META}\" content=\"content.mpak {}\">\n</head>",
                "0".repeat(64)
            ),
        );
        std::fs::write(site.join(PAGE_FILE), dev_page).unwrap();
        let out = temp("pins-variants-out");
        let release = pack_web(&request(site, 16), &out).unwrap();
        let page = std::fs::read_to_string(out.join(PAGE_FILE)).unwrap();
        let [bc, etc2] = &release.packages[..] else {
            panic!("{:?}", release.packages);
        };
        for package in [bc, etc2] {
            let shipped = std::fs::read(out.join(&package.path)).unwrap();
            assert_eq!(package.digest, digest_of(&shipped), "{}", package.path);
        }
        assert_eq!(etc2.build_id, 9);
        assert_eq!(page.matches(CONTENT_DIGESTS_META).count(), 1, "{page}");
        assert!(!page.contains("content.mpak "), "{page}");
        assert!(
            page.contains(&format!(
                "<meta name=\"{CONTENT_DIGESTS_META}\" content=\"{} {}; {} {}\">",
                bc.path, bc.digest, etc2.path, etc2.digest
            )),
            "{page}"
        );
        // Without a package the page pins none.
        let site = self::site("pins-bare", 64, false);
        let out = temp("pins-bare-out");
        let release = pack_web(&request(site, 16), &out).unwrap();
        assert!(release.packages.is_empty());
        let page = std::fs::read_to_string(out.join(PAGE_FILE)).unwrap();
        assert!(!page.contains(CONTENT_DIGESTS_META), "{page}");
    }

    /// IO-24: a package without leaves, one with a corrupt block and one that does not open are
    /// refused before anything is written: a release never pins broken content.
    #[test]
    fn a_package_the_release_cannot_pin_is_refused_before_anything_is_written() {
        let site = site("unpinnable", 64, false);
        let out = temp("unpinnable-out");
        std::fs::write(site.join(CONTENT_FILE), mpak(7, false)).unwrap();
        let err = pack_web(&request(site.clone(), 16), &out)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("content.mpak has no block hash table") && err.contains("re-cook"),
            "{err}"
        );
        assert!(!out.exists());
        let mut corrupt = mpak(7, true);
        let header =
            euc_io::package::PackageHeader::read(&corrupt[..euc_io::package::HEADER_SIZE as usize])
                .unwrap();
        corrupt[header.data_off as usize + 100] ^= 1;
        std::fs::write(site.join(CONTENT_FILE), &corrupt).unwrap();
        let err = pack_web(&request(site.clone(), 16), &out)
            .unwrap_err()
            .to_string();
        assert!(err.contains("do not match its hashes"), "{err}");
        assert!(!out.exists());
        // The ETC2 package is checked too.
        std::fs::write(site.join(CONTENT_FILE), mpak(7, true)).unwrap();
        std::fs::write(site.join(CONTENT_ETC2_FILE), vec![9u8; 2048]).unwrap();
        let err = pack_web(&request(site, 16), &out).unwrap_err().to_string();
        assert!(err.contains("content-etc2.mpak does not open"), "{err}");
        assert!(!out.exists());
    }

    /// IO-37: a release whose wasm carries a content key ships only packages signed with it, both
    /// of them; one with two keys is refused, and one with none says its content is not checked.
    #[test]
    fn a_web_release_ships_only_packages_its_wasm_trusts() {
        use crate::pack::tests::test_key;
        use crate::sign::SigningKey;
        let key = test_key(crate::KeyKind::Release, "web-release");
        let other = test_key(crate::KeyKind::Release, "web-other");
        let id = key.public_key().key_id();
        let pack = |name: &str, keys: &[&SigningKey], signers: [Option<&SigningKey>; 2]| {
            let site = site(name, 64, false);
            let wasm = site.join(WASM_FILE);
            let mut bytes = std::fs::read(&wasm).unwrap();
            for key in keys {
                bytes.extend(crate::content_key_value(&key.public_key()).into_bytes());
            }
            std::fs::write(&wasm, bytes).unwrap();
            for (file, build, signer) in [
                (CONTENT_FILE, 7, signers[0]),
                (CONTENT_ETC2_FILE, 9, signers[1]),
            ] {
                std::fs::write(site.join(file), mpak(build, true)).unwrap();
                if let Some(signer) = signer {
                    euc_io::sign_package(&site.join(file), signer).unwrap();
                }
            }
            let out = temp(&format!("{name}-out"));
            let packed = pack_web(&request(site, 16), &out).map_err(|err| err.to_string());
            assert_eq!(out.exists(), packed.is_ok(), "a refusal writes nothing");
            packed
        };
        let release = pack("trusted", &[&key], [Some(&key), Some(&key)]).unwrap();
        assert_eq!(release.content_key.as_deref(), Some(id.as_str()));
        assert!(
            release
                .report()
                .contains(&format!("content signature: checked with key {id}\n")),
            "{}",
            release.report()
        );
        for (name, signers, package, why) in [
            (
                "trusted-unsigned",
                [None, None],
                CONTENT_FILE,
                "is not signed",
            ),
            (
                "trusted-other",
                [Some(&other), Some(&key)],
                CONTENT_FILE,
                "its signature does not match",
            ),
            (
                "trusted-etc2",
                [Some(&key), Some(&other)],
                CONTENT_ETC2_FILE,
                "its signature does not match",
            ),
        ] {
            let err = pack(name, &[&key], signers).unwrap_err();
            assert!(
                err.contains(&format!("`{package}`")) && err.contains(why) && err.contains(&id),
                "{name}: {err}"
            );
        }
        let err = pack("trusted-two", &[&key, &other], [Some(&key), Some(&key)]).unwrap_err();
        assert!(err.contains("more than one content key"), "{err}");
        let release = pack("trusted-none", &[], [None, None]).unwrap();
        assert_eq!(release.content_key, None);
        assert!(release
            .report()
            .contains("content signature: not checked (built without --key)\n"));
    }

    #[test]
    fn the_bindings_load_the_hashed_wasm() {
        let site = site("bindings", 64, false);
        let out = temp("bindings-out");
        let release = pack_web(&request(site, 16), &out).unwrap();
        let wasm = release.files.iter().find(|f| f.from == WASM_FILE).unwrap();
        let module = release
            .files
            .iter()
            .find(|f| f.from == MODULE_FILE)
            .unwrap();
        let module = std::fs::read_to_string(out.join(&module.path)).unwrap();
        assert!(
            module.contains(&format!("new URL('{}', import.meta.url)", wasm.path)),
            "{module}"
        );
        assert_eq!(
            wasm.path,
            hashed_name(WASM_FILE, &std::fs::read(out.join(&wasm.path)).unwrap())
        );
    }

    #[test]
    fn a_page_or_bindings_of_another_shape_are_refused() {
        let site = site("shape", 64, false);
        std::fs::write(
            site.join(MODULE_FILE),
            MODULE.replace("'game_bg.wasm'", "'other.wasm'"),
        )
        .unwrap();
        let err = pack_web(&request(site.clone(), 16), &temp("shape-out")).unwrap_err();
        assert!(err.to_string().contains("game.js") && err.to_string().contains("0 times"));
        std::fs::write(site.join(MODULE_FILE), MODULE).unwrap();
        std::fs::write(
            site.join(PAGE_FILE),
            PAGE.replace("init();", "import \"./game.js\"; init();"),
        )
        .unwrap();
        let out = temp("shape-out");
        let err = pack_web(&request(site, 16), &out).unwrap_err();
        assert!(
            err.to_string().contains("index.html") && err.to_string().contains("2 times"),
            "{err}"
        );
        assert!(!out.exists());
    }

    #[test]
    fn gzip_and_brotli_round_trip_and_gzip_has_no_time() {
        let text: Vec<u8> = (0..50_000u32)
            .flat_map(|i| format!("line {} ", i % 97).into_bytes())
            .collect();
        let gz = gzip(&text);
        assert_eq!(&gz[..4], &[0x1f, 0x8b, 8, 0], "magic, deflate, no flags");
        assert_eq!(&gz[4..8], &[0, 0, 0, 0], "no time");
        let body = &gz[10..gz.len() - 8];
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(body).unwrap(), text);
        let trailer = &gz[gz.len() - 8..];
        assert_eq!(
            u32::from_le_bytes(trailer[..4].try_into().unwrap()),
            crc32(&text)
        );
        assert_eq!(
            u32::from_le_bytes(trailer[4..].try_into().unwrap()),
            text.len() as u32
        );
        // The standard check value of CRC-32.
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let br = brotli(&text);
        assert!(br.len() < text.len() / 10);
        let mut back = Vec::new();
        brotli::BrotliDecompress(&mut br.as_slice(), &mut back).unwrap();
        assert_eq!(back, text);
        assert_eq!(gzip(&text), gz);
        assert_eq!(brotli(&text), br);
    }

    #[test]
    fn a_web_release_is_the_same_bytes_twice() {
        let site = site("twice", 4096, true);
        let (a, b) = (temp("twice-a"), temp("twice-b"));
        pack_web(&request(site.clone(), 16), &a).unwrap();
        pack_web(&request(site, 16), &b).unwrap();
        let (a, b) = (files_of(&a), files_of(&b));
        assert_eq!(a, b);
        // Every compressed file sits beside its file.
        for name in a.keys() {
            if let Some(base) = name
                .strip_suffix(".br")
                .or_else(|| name.strip_suffix(".gz"))
            {
                assert!(a.contains_key(base), "{name}");
            }
        }
        assert!(a.keys().any(|name| name.ends_with(".wasm.br")));
        assert!(a.keys().any(|name| name.ends_with(".wasm.gz")));
    }

    #[test]
    fn a_wasm_over_the_limit_fails_before_anything_is_written() {
        assert!(check_wasm_size(1_000_000, 1).is_ok());
        let err = check_wasm_size(1_000_001, 1).unwrap_err().to_string();
        assert!(
            err.contains("package.web_max_wasm_mb") && err.contains("1 MB"),
            "{err}"
        );
        let site = site("limit", 1_000_001, false);
        let out = temp("limit-out");
        let err = pack_web(&request(site.clone(), 1), &out).unwrap_err();
        assert!(err.to_string().contains("over package.web_max_wasm_mb"));
        assert!(!out.exists());
        assert!(!crate::sibling(&out, ".part").exists());
        let release = pack_web(&request(site, 2), &out).unwrap();
        assert_eq!(release.wasm_bytes, 1_000_001);
        assert!(release.report().contains("wasm: 1.00 MB of 2 MB"));
    }

    #[test]
    fn a_stray_file_in_the_site_is_refused() {
        let site = site("stray", 64, false);
        std::fs::write(site.join("secret.txt"), "x").unwrap();
        let out = temp("stray-out");
        let err = pack_web(&request(site.clone(), 16), &out).unwrap_err();
        assert!(err.to_string().contains("secret.txt"), "{err}");
        assert!(!out.exists());
        std::fs::remove_file(site.join("secret.txt")).unwrap();
        std::fs::remove_file(site.join(WASM_FILE)).unwrap();
        let err = pack_web(&request(site.clone(), 16), &out).unwrap_err();
        assert!(err.to_string().contains("game_bg.wasm"), "{err}");
        // An existing release is never written over.
        std::fs::create_dir_all(&out).unwrap();
        let err = pack_web(&request(site, 16), &out).unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
    }

    #[test]
    fn headers_cache_hashed_files_for_a_year_and_revalidate_the_page() {
        let site = site("headers", 64, true);
        let out = temp("headers-out");
        let release = pack_web(&request(site, 16), &out).unwrap();
        let headers = std::fs::read_to_string(out.join(HEADERS_FILE)).unwrap();
        let rule = |path: &str| {
            let at = headers.find(&format!("/{path}\n")).unwrap();
            headers[at..]
                .lines()
                .skip(1)
                .take_while(|line| line.starts_with("  "))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(rule(PAGE_FILE).contains("no-cache"));
        assert!(headers.contains("/\n  Cache-Control: no-cache\n"));
        for file in &release.files {
            let want = if file.immutable {
                IMMUTABLE
            } else {
                "no-cache"
            };
            assert!(rule(&file.path).contains(want), "{}", file.path);
        }
        let wasm = release.files.iter().find(|f| f.from == WASM_FILE).unwrap();
        assert!(rule(&wasm.path).contains("Content-Type: application/wasm"));
        assert!(!headers.contains("Content-Encoding"));
    }

    #[test]
    fn without_wasm_opt_the_report_says_so() {
        let site = site("no-opt", 64, false);
        let out = temp("no-opt-out");
        let mut asked = request(site, 16);
        asked.wasm_opt = WasmOpt::Auto;
        let release = pack_web_with(
            &asked,
            &out,
            std::ffi::OsStr::new("euc-no-such-wasm-opt-program"),
        )
        .unwrap();
        assert_eq!(release.wasm_opt, WasmOptOutcome::NotInstalled);
        let report = release.report();
        assert!(report.contains("wasm-opt: not installed"), "{report}");
        assert!(report.contains("wasm: 0.00 MB of 16 MB"), "{report}");
        assert!(out.join(PAGE_FILE).is_file());
        let skipped = pack_web(
            &request(self::site("skip", 64, false), 16),
            &temp("skip-out"),
        )
        .unwrap()
        .report();
        assert!(skipped.contains("wasm-opt: skipped"), "{skipped}");
    }

    #[test]
    fn the_wasm_opt_version_is_binaryens_release_number() {
        assert_eq!(
            wasm_opt_version("wasm-opt version 123 (version_123)"),
            Some(123)
        );
        assert_eq!(wasm_opt_version("wasm-opt version 108"), Some(108));
        assert_eq!(wasm_opt_version("wasm-opt version_123"), None);
        assert_eq!(wasm_opt_version("wasm-opt"), None);
    }

    /// PKG-27: binaryen 108 writes a wasm that does not start, so an old `wasm-opt` is not run;
    /// the report names the one found and the one needed, and the release still packs.
    #[cfg(unix)]
    #[test]
    fn an_old_wasm_opt_is_not_run() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("old-opt-tool");
        std::fs::create_dir_all(&dir).unwrap();
        let ran = dir.join("ran");
        let tool = dir.join("wasm-opt");
        // Prints its version; any other call records that it ran and fails.
        std::fs::write(
            &tool,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'wasm-opt version 108'; exit 0; fi\n\
                 touch '{}'\nexit 1\n",
                ran.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let site = site("old-opt", 64, false);
        let out = temp("old-opt-out");
        let mut asked = request(site, 16);
        asked.wasm_opt = WasmOpt::Auto;
        let release = pack_web_with(&asked, &out, tool.as_os_str()).unwrap();
        assert_eq!(
            release.wasm_opt,
            WasmOptOutcome::TooOld {
                version: "wasm-opt version 108".into()
            }
        );
        assert!(!ran.exists(), "an old wasm-opt must not be run on the wasm");
        let report = release.report();
        assert!(
            report.contains("the one found (wasm-opt version 108) is older than binaryen 110"),
            "{report}"
        );
        assert!(out.join(PAGE_FILE).is_file());
        // A version that cannot be read is not called old.
        let unread = WebRelease {
            wasm_opt: WasmOptOutcome::TooOld {
                version: "wasm-opt (custom)".into(),
            },
            ..release
        }
        .report();
        assert!(
            unread.contains("the version of the one found (wasm-opt (custom)) could not be read"),
            "{unread}"
        );
    }
}
