//! The dedicated-server container image (PKG-03): an OCI image layout built from a `server-ship`
//! binary, written without Docker or a registry client.
//!
//! The layout is the OCI image-layout directory: `oci-layout`, `index.json` and
//! `blobs/sha256/<hex>` holding one uncompressed tar layer (the binary at `/server/<bin>` and
//! `NOTICES.txt` beside it), the image config and the image manifest. Beside it,
//! `images/server.json` is the engine's [`ServerImage`] descriptor that online services'
//! allocations take the digest from. The same inputs give the same bytes: every tar entry has
//! mtime 0, uid and gid 0 and an explicit mode, entries are sorted, and every JSON document is
//! written with sorted keys and no spaces.
//!
//! The rulings are in the PKG-03 plan review (Decision Maker, 2026-11-09):
//!
//! - The image runs as `65532:65532` ([`SERVER_USER`]), never root, with the binary as its
//!   `Entrypoint` and an empty `Cmd` for the allocator's arguments.
//! - The transport port is exposed as `<port>/udp` and named by the
//!   `org.eucalyptus.health-port` label; OCI has no health-check field.
//! - With `package.server_base_image` empty the image is `FROM scratch`, so the binary must be
//!   self-contained: an ELF with no `PT_INTERP` and no `DT_NEEDED`, or the pack is refused. A
//!   named base is recorded in the `org.opencontainers.image.base.*` annotations and the
//!   descriptor says `needs_base`: assembling it onto the base is a later step.
//! - The build is proved free of editor and tools code: no `client` or `tool` crate in the
//!   binary's dependency closure and no `editor` or `tools` feature in its resolved features.
//!   The proof is in the config's labels and in `images/server.json`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::digest::hex_encode;
use crate::{Arch, BuildId, Digest, PackageError};

/// The user and group the server runs as: distroless's `nonroot`, never 0.
pub const SERVER_USER: &str = "65532:65532";
/// The folder inside the image that holds the binary and its notices.
pub const SERVER_DIR: &str = "server";
/// The engine's descriptor, relative to the output folder.
pub const DESCRIPTOR_FILE: &str = "images/server.json";
/// The descriptor's format version.
pub const DESCRIPTOR_FORMAT: u32 = 1;
/// Why a dynamically linked binary is refused while the base is empty.
pub const DYNAMIC_REFUSAL: &str =
    "a dynamically linked server needs package.server_base_image and a base-assembly step";

const LAYER_MEDIA: &str = "application/vnd.oci.image.layer.v1.tar";
const CONFIG_MEDIA: &str = "application/vnd.oci.image.config.v1+json";
const MANIFEST_MEDIA: &str = "application/vnd.oci.image.manifest.v1+json";
const INDEX_MEDIA: &str = "application/vnd.oci.image.index.v1+json";

/// A workspace crate the server binary links, with its `package.metadata.euc.side`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedCrate {
    pub name: String,
    pub side: String,
}

/// What the image proves about its build: editor and tools code is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureProof {
    pub editor: bool,
    pub tools: bool,
}

/// The base image a dynamically linked server is assembled onto, from
/// `package.server_base_image` (`name` or `name@sha256:<hex>`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseImage {
    pub name: String,
    pub digest: Option<String>,
}

impl BaseImage {
    /// The setting's value; empty means none (`FROM scratch`).
    pub fn parse(text: &str) -> Result<Option<Self>, PackageError> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let (name, digest) = match text.split_once('@') {
            Some((name, digest)) => {
                let hex = digest.strip_prefix("sha256:").unwrap_or("");
                if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(PackageError::Invalid(format!(
                        "package.server_base_image {text:?}: the digest must be sha256:<64 hex digits>"
                    )));
                }
                (name, Some(digest.to_ascii_lowercase()))
            }
            None => (text, None),
        };
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err(PackageError::Invalid(format!(
                "package.server_base_image {text:?} is not an image reference"
            )));
        }
        Ok(Some(Self {
            name: name.into(),
            digest,
        }))
    }
}

/// How an ELF binary is linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkage {
    /// No program interpreter and no needed libraries: runs on an empty filesystem.
    Static,
    /// A program interpreter, needed shared libraries, or both.
    Dynamic { interpreter: bool, needed: usize },
}

/// The engine's server image descriptor (`images/server.json`), which online services'
/// `ServerAllocation` takes the image from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerImage {
    pub format: u32,
    /// blake3 of the OCI manifest bytes: the engine's own content address.
    pub digest: Digest,
    /// `sha256:<hex>` of the same bytes: the digest registries and runtimes use.
    pub oci_digest: String,
    pub build_id: BuildId,
    pub arch: Arch,
    pub health_port: u16,
    pub features_proof: FeatureProof,
    pub user: String,
    pub entrypoint: Vec<String>,
    /// The base the binary must be assembled onto, or none for a scratch image.
    pub base: Option<BaseImage>,
    /// True when `base` is set: this layout is not runnable until it is assembled onto it.
    pub needs_base: bool,
}

/// Everything a server image is made from.
#[derive(Clone, Debug)]
pub struct ServerImageInput<'a> {
    /// The `server-ship` binary's file name inside `/server`.
    pub binary_name: &'a str,
    pub binary: &'a [u8],
    /// `NOTICES.txt` for the build, written beside the binary.
    pub notices: &'a str,
    pub build_id: BuildId,
    pub arch: Arch,
    /// The transport port: exposed over UDP and named as the health port.
    pub health_port: u16,
    /// Every workspace crate in the binary's normal dependency closure.
    pub crates: &'a [LinkedCrate],
    /// The build's resolved features, as `crate/feature`.
    pub features: &'a [String],
    pub base: Option<BaseImage>,
}

/// A built image: each file of the layout by its path under the output folder, and the
/// descriptor.
#[derive(Clone, Debug)]
pub struct ServerImageLayout {
    pub files: BTreeMap<String, Vec<u8>>,
    pub image: ServerImage,
}

impl ServerImageLayout {
    /// Writes every file under `out`, replacing what is there.
    pub fn write(&self, out: &Path) -> Result<(), PackageError> {
        for (path, bytes) in &self.files {
            let path = out.join(path);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|err| PackageError::io(dir, err))?;
            }
            std::fs::write(&path, bytes).map_err(|err| PackageError::io(&path, err))?;
        }
        Ok(())
    }

    /// The parsed image config, for checks.
    pub fn config(&self) -> Result<Value, PackageError> {
        let manifest = self.json(&self.blob_path(&self.image.oci_digest))?;
        let config = manifest["config"]["digest"]
            .as_str()
            .ok_or_else(|| PackageError::format("server image", "the manifest names no config"))?;
        self.json(&self.blob_path(config))
    }

    /// The layer's tar bytes.
    pub fn layer(&self) -> Result<&[u8], PackageError> {
        let manifest = self.json(&self.blob_path(&self.image.oci_digest))?;
        let layer = manifest["layers"][0]["digest"]
            .as_str()
            .ok_or_else(|| PackageError::format("server image", "the manifest names no layer"))?;
        self.files
            .get(&self.blob_path(layer))
            .map(Vec::as_slice)
            .ok_or_else(|| PackageError::MissingFile(layer.into()))
    }

    fn blob_path(&self, digest: &str) -> String {
        format!("blobs/sha256/{}", digest.trim_start_matches("sha256:"))
    }

    fn json(&self, path: &str) -> Result<Value, PackageError> {
        let bytes = self
            .files
            .get(path)
            .ok_or_else(|| PackageError::MissingFile(path.into()))?;
        serde_json::from_slice(bytes).map_err(|err| PackageError::format(path, err))
    }
}

/// Proves the build carries no editor or tools code: no `client` or `tool` crate and no
/// `editor` or `tools` feature.
pub fn prove_features(
    crates: &[LinkedCrate],
    features: &[String],
) -> Result<FeatureProof, PackageError> {
    let wrong: Vec<String> = crates
        .iter()
        .filter(|c| c.side == "client" || c.side == "tool")
        .map(|c| format!("{} ({})", c.name, c.side))
        .collect();
    if !wrong.is_empty() {
        return Err(PackageError::Invalid(format!(
            "a server image links no client or tool crate, but this build links {}",
            wrong.join(", ")
        )));
    }
    let on: Vec<&str> = features
        .iter()
        .map(String::as_str)
        .filter(|f| {
            let name = f.rsplit('/').next().unwrap_or(f);
            name == "editor" || name == "tools"
        })
        .collect();
    if !on.is_empty() {
        return Err(PackageError::Invalid(format!(
            "a server image is built with editor and tools off, but this build turns on {}",
            on.join(", ")
        )));
    }
    Ok(FeatureProof {
        editor: false,
        tools: false,
    })
}

/// What the packer reads from an ELF executable's header and program headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElfInfo {
    /// `e_type`: 2 an executable, 3 a position-independent executable.
    pub kind: u16,
    /// `e_machine`: 62 x86_64, 183 aarch64.
    pub machine: u16,
    pub linkage: Linkage,
}

/// The `e_machine` of an architecture's ELF files.
pub fn elf_machine(arch: Arch) -> u16 {
    match arch {
        Arch::X86_64 => 62,
        Arch::Aarch64 => 183,
    }
}

/// Reads `bytes`, a 64-bit ELF file: its type, machine, `PT_INTERP` program header and the
/// `DT_NEEDED` entries of its dynamic section. Offsets are checked, so a crafted header is a
/// "truncated ELF file", never a panic.
pub fn elf_info(bytes: &[u8]) -> Result<ElfInfo, PackageError> {
    let bad = |why: &str| PackageError::format("server binary", why);
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" {
        return Err(bad("not an ELF file"));
    }
    if bytes[4] != 2 {
        return Err(bad("not a 64-bit ELF file"));
    }
    let little = match bytes[5] {
        1 => true,
        2 => false,
        _ => return Err(bad("unknown ELF byte order")),
    };
    let int = |at: usize, len: usize| -> Result<u64, PackageError> {
        let slice = at
            .checked_add(len)
            .and_then(|end| bytes.get(at..end))
            .ok_or_else(|| bad("truncated ELF file"))?;
        let mut out = 0u64;
        for i in 0..len {
            let b = if little { slice[len - 1 - i] } else { slice[i] };
            out = (out << 8) | u64::from(b);
        }
        Ok(out)
    };
    let usize_of = |v: u64| usize::try_from(v).map_err(|_| bad("truncated ELF file"));
    let at = |base: usize, step: usize, i: usize| {
        step.checked_mul(i)
            .and_then(|o| base.checked_add(o))
            .ok_or_else(|| bad("truncated ELF file"))
    };
    let kind = int(0x10, 2)? as u16;
    let machine = int(0x12, 2)? as u16;
    let phoff = usize_of(int(0x20, 8)?)?;
    let phentsize = usize_of(int(0x36, 2)?)?;
    let phnum = usize_of(int(0x38, 2)?)?;
    if phentsize < 56 {
        return Err(bad("bad program header size"));
    }
    let mut interpreter = false;
    let mut dynamic = None;
    for i in 0..phnum {
        let header = at(phoff, phentsize, i)?;
        match int(header, 4)? {
            3 => interpreter = true,
            2 => {
                dynamic = Some((
                    usize_of(int(at(header, 1, 8)?, 8)?)?,
                    usize_of(int(at(header, 1, 32)?, 8)?)?,
                ))
            }
            _ => {}
        }
    }
    let mut needed = 0;
    if let Some((offset, size)) = dynamic {
        for entry in 0..size / 16 {
            match int(at(offset, 16, entry)?, 8)? {
                0 => break,
                1 => needed += 1,
                _ => {}
            }
        }
    }
    let linkage = if interpreter || needed > 0 {
        Linkage::Dynamic {
            interpreter,
            needed,
        }
    } else {
        Linkage::Static
    };
    Ok(ElfInfo {
        kind,
        machine,
        linkage,
    })
}

/// How `bytes`, an ELF executable, is linked ([`elf_info`]).
pub fn elf_linkage(bytes: &[u8]) -> Result<Linkage, PackageError> {
    elf_info(bytes).map(|info| info.linkage)
}

/// Checks the binary is an executable for `arch`, with or without a base, and static when
/// there is no base.
fn check_binary(bytes: &[u8], arch: Arch, base: bool) -> Result<(), PackageError> {
    let info = elf_info(bytes)?;
    if info.kind != 2 && info.kind != 3 {
        return Err(PackageError::Invalid(format!(
            "the server binary is ELF type {}, not an executable (2) or a position-independent \
             executable (3)",
            info.kind
        )));
    }
    let want = elf_machine(arch);
    if info.machine != want {
        return Err(PackageError::Invalid(format!(
            "the server binary is for ELF machine {}, but the target {} needs machine {want}",
            info.machine,
            arch.as_str()
        )));
    }
    if !base && info.linkage != Linkage::Static {
        return Err(PackageError::Invalid(DYNAMIC_REFUSAL.into()));
    }
    Ok(())
}

/// Builds the image layout. Refuses a build that links a client or tool crate or turns on an
/// editor or tools feature, a binary name that is not a plain file name, port 0, a binary that
/// is not an ELF executable for the target's architecture, and a dynamically linked binary
/// while there is no base.
pub fn build_server_image(input: &ServerImageInput<'_>) -> Result<ServerImageLayout, PackageError> {
    let proof = prove_features(input.crates, input.features)?;
    let name = input.binary_name;
    if name.is_empty()
        || name.len() > 64
        || name.contains(['/', '\\'])
        || name == "."
        || name == ".."
    {
        return Err(PackageError::BadPath(name.into()));
    }
    if input.health_port == 0 {
        return Err(PackageError::Invalid(
            "the server image needs its transport port".into(),
        ));
    }
    check_binary(input.binary, input.arch, input.base.is_some())?;
    let entry = format!("/{SERVER_DIR}/{name}");
    let layer = tar(&[
        TarEntry::Dir(SERVER_DIR),
        TarEntry::File(
            &format!("{SERVER_DIR}/NOTICES.txt"),
            0o444,
            input.notices.as_bytes(),
        ),
        TarEntry::File(&format!("{SERVER_DIR}/{name}"), 0o555, input.binary),
    ]);
    let layer_id = sha256(&layer);
    let arch = match input.arch {
        Arch::X86_64 => "amd64",
        Arch::Aarch64 => "arm64",
    };
    let port = input.health_port;
    let labels = json!({
        "org.eucalyptus.build-id": input.build_id.to_hex(),
        "org.eucalyptus.editor": "false",
        "org.eucalyptus.health-port": port.to_string(),
        "org.eucalyptus.tools": "false",
    });
    let config = canonical(&json!({
        "architecture": arch,
        "os": "linux",
        "config": {
            "User": SERVER_USER,
            "Entrypoint": [entry],
            "Cmd": [],
            "WorkingDir": format!("/{SERVER_DIR}"),
            "ExposedPorts": { format!("{port}/udp"): {} },
            "Labels": labels,
        },
        "rootfs": { "type": "layers", "diff_ids": [layer_id] },
    }));
    let config_id = sha256(config.as_bytes());
    let mut annotations = BTreeMap::new();
    annotations.insert(
        "org.opencontainers.image.revision".to_string(),
        input.build_id.to_hex(),
    );
    if let Some(base) = &input.base {
        annotations.insert(
            "org.opencontainers.image.base.name".into(),
            base.name.clone(),
        );
        if let Some(digest) = &base.digest {
            annotations.insert(
                "org.opencontainers.image.base.digest".into(),
                digest.clone(),
            );
        }
    }
    let manifest = canonical(&json!({
        "schemaVersion": 2,
        "mediaType": MANIFEST_MEDIA,
        "config": { "mediaType": CONFIG_MEDIA, "digest": config_id, "size": config.len() },
        "layers": [{ "mediaType": LAYER_MEDIA, "digest": layer_id, "size": layer.len() }],
        "annotations": annotations,
    }));
    let manifest_id = sha256(manifest.as_bytes());
    let index = canonical(&json!({
        "schemaVersion": 2,
        "mediaType": INDEX_MEDIA,
        "manifests": [{
            "mediaType": MANIFEST_MEDIA,
            "digest": manifest_id,
            "size": manifest.len(),
            "platform": { "architecture": arch, "os": "linux" },
        }],
    }));
    let image = ServerImage {
        format: DESCRIPTOR_FORMAT,
        digest: Digest::of(manifest.as_bytes()),
        oci_digest: manifest_id.clone(),
        build_id: input.build_id,
        arch: input.arch,
        health_port: port,
        features_proof: proof,
        user: SERVER_USER.into(),
        entrypoint: vec![entry],
        needs_base: input.base.is_some(),
        base: input.base.clone(),
    };
    let descriptor =
        serde_json::to_value(&image).map_err(|err| PackageError::format(DESCRIPTOR_FILE, err))?;
    let blob = |id: &str| format!("blobs/sha256/{}", id.trim_start_matches("sha256:"));
    let mut files = BTreeMap::new();
    files.insert(
        "oci-layout".to_string(),
        canonical(&json!({ "imageLayoutVersion": "1.0.0" })).into_bytes(),
    );
    files.insert("index.json".into(), index.into_bytes());
    files.insert(blob(&layer_id), layer);
    files.insert(blob(&config_id), config.into_bytes());
    files.insert(blob(&manifest_id), manifest.into_bytes());
    files.insert(DESCRIPTOR_FILE.into(), canonical(&descriptor).into_bytes());
    Ok(ServerImageLayout { files, image })
}

/// The workspace crates a build of `package` for `triple` with `features` links, with their
/// sides, and the features each turns on, as `crate/feature`: from `cargo tree` over normal
/// edges, which resolves features for that package alone, and the sides from
/// `cargo metadata --no-deps`.
pub fn build_closure(
    engine_root: &Path,
    package: &str,
    triple: &str,
    features: &[String],
) -> Result<(Vec<LinkedCrate>, Vec<String>), PackageError> {
    let cargo = crate::tool::cargo();
    let manifest = engine_root.join("Cargo.toml").display().to_string();
    let mut args: Vec<String> = [
        "tree",
        "-e",
        "normal",
        "--prefix",
        "none",
        "-f",
        "{p}|{f}",
        "--target",
        triple,
        "-p",
        package,
        "--manifest-path",
    ]
    .iter()
    .map(|arg| (*arg).to_string())
    .collect();
    args.push(manifest.clone());
    if !features.is_empty() {
        args.push("--features".into());
        args.push(features.join(","));
    }
    let tree = crate::tool::run(&cargo, &args, Some(engine_root))?;
    let metadata = crate::tool::run(
        &cargo,
        &[
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
            &manifest,
        ],
        Some(engine_root),
    )?;
    closure_from(
        &String::from_utf8_lossy(&tree.stdout),
        &String::from_utf8_lossy(&metadata.stdout),
    )
}

/// [`build_closure`] over the text of `cargo tree -f "{p}|{f}" --prefix none` and of
/// `cargo metadata --no-deps`. Crates outside the workspace have no side and are left out.
pub fn closure_from(
    tree: &str,
    metadata_json: &str,
) -> Result<(Vec<LinkedCrate>, Vec<String>), PackageError> {
    let meta: Value = serde_json::from_str(metadata_json)
        .map_err(|err| PackageError::format("cargo metadata", err))?;
    let sides: BTreeMap<&str, &str> = meta["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let side = p["metadata"]["euc"]["side"].as_str()?;
            Some((p["name"].as_str()?, side))
        })
        .collect();
    let mut crates = BTreeMap::new();
    let mut features = std::collections::BTreeSet::new();
    for line in tree.lines() {
        let (package, on) = line.split_once('|').unwrap_or((line, ""));
        let Some(name) = package.split_whitespace().next() else {
            continue;
        };
        let Some(side) = sides.get(name) else {
            continue;
        };
        crates.insert(name.to_string(), (*side).to_string());
        let on = on.trim().trim_end_matches("(*)").trim();
        for feature in on.split(',').map(str::trim).filter(|f| !f.is_empty()) {
            features.insert(format!("{name}/{feature}"));
        }
    }
    let crates = crates
        .into_iter()
        .map(|(name, side)| LinkedCrate { name, side })
        .collect();
    Ok((crates, features.into_iter().collect()))
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{}", hex_encode(&Sha256::digest(bytes)))
}

/// JSON with every object's keys sorted and no whitespace.
fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

enum TarEntry<'a> {
    Dir(&'a str),
    File(&'a str, u32, &'a [u8]),
}

/// A POSIX ustar archive of `entries`, in the order given (sorted by the caller), with mtime 0,
/// uid and gid 0 and no user or group names, ended by two zero blocks.
fn tar(entries: &[TarEntry<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let (name, mode, kind, data): (String, u32, u8, &[u8]) = match entry {
            TarEntry::Dir(name) => (format!("{name}/"), 0o755, b'5', &[]),
            TarEntry::File(name, mode, data) => ((*name).to_string(), *mode, b'0', data),
        };
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        octal(&mut header[100..108], u64::from(mode));
        octal(&mut header[108..116], 0);
        octal(&mut header[116..124], 0);
        octal(&mut header[124..136], data.len() as u64);
        octal(&mut header[136..148], 0);
        header[148..156].fill(b' ');
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        octal(&mut header[148..155], u64::from(sum));
        header[155] = b' ';
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// `value` as zero-padded octal digits filling `field` but its last byte, then a NUL.
fn octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let text = format!("{value:0digits$o}");
    field[..digits].copy_from_slice(&text.as_bytes()[text.len() - digits..]);
    field[digits] = 0;
}
