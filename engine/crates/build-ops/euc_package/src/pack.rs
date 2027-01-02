//! The packer: stage the install image, sign the code, hash and chunk every file, then write
//! and sign the manifest.
//!
//! The image layout is per OS. Windows and Linux put the binary at the root with `content/`,
//! `pso/` and the notices beside it. macOS builds `<Product>.app` with the binary in
//! `Contents/MacOS/`, content, the PSO payload and the notices in `Contents/Resources/`, and a
//! generated `Info.plist`; the manifest and its signature sit beside the bundle so they do not
//! break its code signature.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_kernel::JobSystem;

use crate::chunk::scan_file;
use crate::codesign::{sign_image, CodeSignConfig, CodeSignOutcome};
use crate::content_key::{the_content_key, CONTENT_KEY_ENV};
use crate::integrity::{build_manifest_in, integrity_text};
use crate::machine_paths::MachinePaths;
use crate::manifest::{check_name, check_rel_path, MANIFEST_FORMAT};
use crate::notices::{Notices, NOTICES_JSON_FILE, NOTICES_TEXT_FILE};
use crate::settings::PackageSettings;
use crate::sign::SigningKey;
use crate::symbols::{prepare_executable, publish_release, ReleaseBinary, SymbolsPolicy};
use crate::target::{PcOs, PcStore};
use crate::verify::files_under;
use crate::warmup::{pso_entries, PSO_MANIFEST_FILE};
use crate::{
    BuildId, ChunkParams, Digest, FileRole, MpakEntry, MpakRoot, NoticesRef, PackageError,
    PackageManifest, PackagedFile, PlatformTarget, PsoPayloadRef, PublicKey, INTEGRITY_FILE,
    MANIFEST_FILE, SIGNATURE_FILE,
};

/// Everything one package is made from.
#[derive(Clone, Debug)]
pub struct PackRequest {
    pub product: String,
    pub version: String,
    pub target: PlatformTarget,
    /// Build profile name, recorded in the manifest.
    pub profile: String,
    /// Shipping packages refuse dev keys.
    pub shipping: bool,
    /// From CI; derived from the contents when absent.
    pub build_id: Option<BuildId>,
    /// The built game binary.
    pub executable: PathBuf,
    /// Files that sit beside the binary, such as shared libraries.
    pub runtime_dir: Option<PathBuf>,
    /// Cooked content: `.mpak` packages, the `.mreg` registry, loose cooked files. A content
    /// cook's output folder (`content.mpak` and its `notices/`) ships without the cook's
    /// reports ([`COOK_REPORTS`]). A game that ships uncooked content gives its content folder;
    /// its `.meta` sidecars are left out.
    pub content_dir: Option<PathBuf>,
    /// The materials cook's PSO payload: `pso_manifest.ron` and its blobs.
    pub pso_dir: Option<PathBuf>,
    pub notices: Notices,
    /// macOS bundle identifier. Required for shipping macOS packages.
    pub bundle_id: Option<String>,
    /// Why the game uses the microphone, which macOS shows the player when it asks them. macOS
    /// ends a program that opens the microphone without one.
    pub microphone_use: Option<String>,
    /// What to do about the executable's symbols (TELE-06). A shipping Linux package must
    /// publish them or decline to.
    pub symbols: SymbolsPolicy,
}

/// Where things go inside an install image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub executable: String,
    /// Folder for runtime files; empty for the image root.
    pub runtime: String,
    pub content: String,
    pub pso: String,
    /// Folder for the notices files; empty for the image root.
    pub notices: String,
    /// The macOS `.app` folder.
    pub bundle: Option<String>,
}

impl Layout {
    pub fn for_target(target: &PlatformTarget, product: &str, binary: &str) -> Self {
        let exe = format!("{binary}{}", target.exe_suffix());
        if target.os() == PcOs::Macos {
            let app = format!("{product}.app");
            Self {
                executable: format!("{app}/Contents/MacOS/{exe}"),
                runtime: format!("{app}/Contents/MacOS"),
                content: format!("{app}/Contents/Resources/content"),
                pso: format!("{app}/Contents/Resources/pso"),
                notices: format!("{app}/Contents/Resources"),
                bundle: Some(app),
            }
        } else {
            Self {
                executable: exe,
                runtime: String::new(),
                content: "content".into(),
                pso: "pso".into(),
                notices: String::new(),
                bundle: None,
            }
        }
    }
}

/// The extension of the asset database's sidecar files, which never ship.
const ASSET_DB_SIDECAR: &str = "meta";

/// What a content cook writes beside its package for people and tools (`euc_asset_pipeline`'s
/// manifest and licence report), which a package leaves out: its notices carry the report.
pub const COOK_REPORTS: [&str; 3] = ["manifest.ron", "licences.json", "licences.md"];

/// A signed install image on disk.
#[derive(Clone, Debug)]
pub struct PackedImage {
    pub dir: PathBuf,
    pub manifest: PackageManifest,
    pub manifest_bytes: Vec<u8>,
    pub signature: Vec<u8>,
    /// `integrity.ron`, the client's anti-cheat build manifest (PKG-13).
    pub integrity: Vec<u8>,
    pub codesign: Vec<CodeSignOutcome>,
    /// The id of the content key the executable carries, which is the key this pack is signed
    /// with (IO-37). `None`: the game does not check its content's signature.
    pub content_key: Option<String>,
}

#[derive(Clone, Debug)]
struct Staged {
    rel: String,
    role: FileRole,
    executable: bool,
}

/// Packs install images. Hashing and chunking run on a kernel job pool sized by
/// `package.jobs`.
pub struct Packager {
    params: ChunkParams,
    jobs: JobSystem,
}

impl Packager {
    pub fn new(settings: &PackageSettings) -> Result<Self, PackageError> {
        Ok(Self {
            params: settings.chunk_params()?,
            jobs: JobSystem::new(settings.worker_count()),
        })
    }

    /// Stages `req` into `image` (which must not exist), signs the code where the platform
    /// tools are configured, writes `manifest.mpman` and signs it into `manifest.sig`.
    pub fn pack(
        &self,
        req: &PackRequest,
        image: &Path,
        key: &SigningKey,
        codesign: &CodeSignConfig,
    ) -> Result<PackedImage, PackageError> {
        check_name("product", &req.product)?;
        check_name("version", &req.version)?;
        if req.shipping && key.kind() == crate::KeyKind::Dev {
            return Err(PackageError::DevKeyForShipping);
        }
        if image.exists() {
            return Err(PackageError::Invalid(format!(
                "{} already exists; packing never writes over an image",
                image.display()
            )));
        }
        std::fs::create_dir_all(image).map_err(|err| PackageError::io(image, err))?;
        let result = self.pack_into(req, image, key, codesign);
        if result.is_err() {
            let _ = std::fs::remove_dir_all(image);
        }
        result
    }

    fn pack_into(
        &self,
        req: &PackRequest,
        image: &Path,
        key: &SigningKey,
        codesign: &CodeSignConfig,
    ) -> Result<PackedImage, PackageError> {
        let binary = req
            .executable
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .ok_or_else(|| PackageError::Invalid("the executable has no file name".into()))?;
        let layout = Layout::for_target(&req.target, &req.product, &binary);
        let mut staged = Vec::new();

        // Symbols first (TELE-06): the binary's id and table are read from the unstripped
        // build output and published, and what goes into the image is stripped after that.
        // Everything below hashes and signs the stripped file.
        let unstripped =
            std::fs::read(&req.executable).map_err(|err| PackageError::io(&req.executable, err))?;
        // A pack for a store ships whether or not it is marked `--shipping` (TELE-06 review,
        // F2): the symbols rule treats it as shipping. Dev and sideload packs stay as built.
        let ships_symbols =
            req.shipping || req.target.store().is_some_and(|s| s != PcStore::Sideload);
        let prepared = prepare_executable(
            &unstripped,
            req.target.os() == PcOs::Linux,
            ships_symbols,
            &req.symbols,
            &MachinePaths::of_this_machine(Some(&req.executable)),
        )?;
        drop(unstripped);
        write_in(image, &layout.executable, &prepared.bytes)?;
        set_executable(&image.join(&layout.executable))?;
        staged.push(Staged {
            rel: layout.executable.clone(),
            role: FileRole::Executable,
            executable: true,
        });
        // The executable first, then each shipped ELF shared library under its own id
        // (PKG-26), so a crash frame in a library is named too.
        let carried = the_content_key(&layout.executable, &prepared.bytes)?;
        let mut published: Vec<ReleaseBinary> = prepared
            .id
            .iter()
            .map(|id| ReleaseBinary {
                name: layout.executable.clone(),
                id: id.clone(),
            })
            .collect();
        if let Some(dir) = &req.runtime_dir {
            for rel in files_under(dir)? {
                let source = dir.join(&rel);
                let target = join_rel(&layout.runtime, &rel);
                if req.target.os() == PcOs::Linux && is_shared_library_name(&rel) {
                    let bytes =
                        std::fs::read(&source).map_err(|err| PackageError::io(&source, err))?;
                    if bytes.starts_with(b"\x7fELF") {
                        // The same steps and checks as the executable: no build-machine folder,
                        // publish under its own build-id, strip, and check it kept that id.
                        let library = prepare_executable(
                            &bytes,
                            true,
                            ships_symbols,
                            &req.symbols,
                            &MachinePaths::of_this_machine(Some(&req.executable)),
                        )
                        .map_err(|err| match err {
                            PackageError::Invalid(why) => {
                                PackageError::Invalid(format!("{target}: {why}"))
                            }
                            other => other,
                        })?;
                        check_rel_path(&target)?;
                        if image.join(&target).exists() {
                            return Err(PackageError::Invalid(format!(
                                "two inputs both land at {target}"
                            )));
                        }
                        write_in(image, &target, &library.bytes)?;
                        if let Some(id) = library.id {
                            published.push(ReleaseBinary {
                                name: target.clone(),
                                id,
                            });
                        }
                    } else {
                        copy_in(image, &source, &target)?;
                    }
                } else {
                    copy_in(image, &source, &target)?;
                }
                let executable = is_executable(&source);
                if executable {
                    set_executable(&image.join(&target))?;
                }
                staged.push(Staged {
                    rel: target,
                    role: FileRole::Runtime,
                    executable,
                });
            }
        }
        let mut registries = 0;
        if let Some(dir) = &req.content_dir {
            let files = files_under(dir)?;
            // A cook's output: its package at the top, its reports beside it.
            let cooked = files
                .iter()
                .any(|rel| !rel.contains('/') && rel.ends_with(".mpak"));
            for rel in files {
                if cooked && COOK_REPORTS.contains(&rel.as_str()) {
                    continue;
                }
                let role = match Path::new(&rel).extension().and_then(|ext| ext.to_str()) {
                    // The asset database's `.meta` sidecars stay in the project: a package
                    // never holds the database, so uncooked content ships without them.
                    Some(ASSET_DB_SIDECAR) => continue,
                    Some("mpak") => FileRole::Package,
                    Some("mreg") => FileRole::Registry,
                    _ => FileRole::Content,
                };
                registries += usize::from(role == FileRole::Registry);
                let target = join_rel(&layout.content, &rel);
                copy_in(image, &dir.join(&rel), &target)?;
                if role == FileRole::Package {
                    // The staged copy's Merkle root is signed with the package key, so the game
                    // can refuse a changed `.mpak` at mount (IO-03). The cook's output is left
                    // as it was.
                    let staged = image.join(&target);
                    euc_io::sign_package(&staged, key).map_err(|err| {
                        PackageError::Invalid(format!("{}: {err}", staged.display()))
                    })?;
                }
                staged.push(Staged {
                    rel: target,
                    role,
                    executable: false,
                });
            }
        }
        if registries > 1 {
            return Err(PackageError::Invalid(
                "the cooked content holds more than one .mreg registry".into(),
            ));
        }
        let packaged = staged.iter().any(|file| file.role == FileRole::Package);
        check_content_key(carried.as_ref(), &key.public_key(), packaged, req.shipping)?;
        let mut pso_entries_count = None;
        if let Some(dir) = &req.pso_dir {
            let manifest_path = dir.join(PSO_MANIFEST_FILE);
            let text = std::fs::read_to_string(&manifest_path)
                .map_err(|err| PackageError::io(&manifest_path, err))?;
            pso_entries_count = Some(pso_entries(&text)?.len() as u32);
            for rel in files_under(dir)? {
                let target = join_rel(&layout.pso, &rel);
                copy_in(image, &dir.join(&rel), &target)?;
                staged.push(Staged {
                    rel: target,
                    role: FileRole::Pso,
                    executable: false,
                });
            }
        }
        let notices_text = join_rel(&layout.notices, NOTICES_TEXT_FILE);
        let notices_json = join_rel(&layout.notices, NOTICES_JSON_FILE);
        write_in(image, &notices_text, req.notices.to_text().as_bytes())?;
        write_in(image, &notices_json, req.notices.to_json()?.as_bytes())?;
        for rel in [&notices_text, &notices_json] {
            staged.push(Staged {
                rel: rel.clone(),
                role: FileRole::Notices,
                executable: false,
            });
        }
        if let Some(bundle) = &layout.bundle {
            let bundle_id = match &req.bundle_id {
                Some(id) => id.clone(),
                None if req.shipping => {
                    return Err(PackageError::Invalid(
                        "a shipping macOS package needs a bundle identifier".into(),
                    ))
                }
                None => format!("local.eucalyptus.{}", req.product.replace('_', "-")),
            };
            let plist = format!("{bundle}/Contents/Info.plist");
            write_in(
                image,
                &plist,
                info_plist(req, &binary, &bundle_id).as_bytes(),
            )?;
            staged.push(Staged {
                rel: plist,
                role: FileRole::Bundle,
                executable: false,
            });
        }

        let mut code_files = vec![layout.executable.clone()];
        if req.target.os() == PcOs::Windows {
            code_files.extend(
                staged
                    .iter()
                    .filter(|file| file.role == FileRole::Runtime)
                    .filter(|file| file.rel.ends_with(".dll") || file.rel.ends_with(".exe"))
                    .map(|file| file.rel.clone()),
            );
        }
        let codesign = sign_image(
            codesign,
            &req.target,
            image,
            &code_files,
            layout.bundle.as_deref(),
        )?;
        if let Some(bundle) = &layout.bundle {
            // codesign and stapler add files inside the bundle (`_CodeSignature/`, the
            // notarisation ticket); they ship and are hashed like the rest.
            let known: std::collections::BTreeSet<String> =
                staged.iter().map(|file| file.rel.clone()).collect();
            for rel in files_under(&image.join(bundle))? {
                let rel = join_rel(bundle, &rel);
                if !known.contains(&rel) {
                    check_rel_path(&rel)?;
                    let executable = is_executable(&image.join(&rel));
                    staged.push(Staged {
                        rel,
                        role: FileRole::Bundle,
                        executable,
                    });
                }
            }
        }

        let mut manifest = self.manifest(req, image, &layout, staged, pso_entries_count)?;
        manifest.symbols = prepared.record.clone();
        if let SymbolsPolicy::Publish { store, .. } = &req.symbols
            && !published.is_empty()
        {
            publish_release(store, manifest.build_id, published)?;
        }
        let manifest_bytes = manifest.seal()?;
        let signature = key.sign_manifest(&manifest, &manifest_bytes)?;
        write_in(image, MANIFEST_FILE, &manifest_bytes)?;
        write_in(image, SIGNATURE_FILE, &signature)?;
        // The client's anti-cheat build manifest (PKG-13), derived from the sealed manifest, so
        // its digests are of the signed, code-signed bytes. Unlisted, so the build id does not
        // depend on it.
        let integrity = integrity_text(&build_manifest_in(image, &manifest)?)?.into_bytes();
        write_in(image, INTEGRITY_FILE, &integrity)?;
        Ok(PackedImage {
            dir: image.to_path_buf(),
            manifest,
            manifest_bytes,
            signature,
            integrity,
            codesign,
            content_key: carried.map(|key| key.key_id()),
        })
    }

    /// Hashes and chunks every staged file on the job pool and assembles the manifest.
    fn manifest(
        &self,
        req: &PackRequest,
        image: &Path,
        layout: &Layout,
        mut staged: Vec<Staged>,
        pso_entries_count: Option<u32>,
    ) -> Result<PackageManifest, PackageError> {
        staged.sort_by(|a, b| a.rel.cmp(&b.rel));
        for pair in staged.windows(2) {
            if pair[0].rel == pair[1].rel {
                return Err(PackageError::Invalid(format!(
                    "two inputs both land at {}",
                    pair[0].rel
                )));
            }
        }
        let expected = staged.len();
        let params = Arc::new(self.params.clone());
        let root = Arc::new(image.to_path_buf());
        let scanned = self.jobs.for_each_chunk(staged, 1, false, move |files| {
            files
                .into_iter()
                .map(|file| {
                    let (chunks, hash, size) = scan_file(&params, &root.join(&file.rel))?;
                    Ok(PackagedFile {
                        path: file.rel,
                        size,
                        hash,
                        role: file.role,
                        executable: file.executable,
                        chunks,
                    })
                })
                .collect::<Vec<Result<PackagedFile, PackageError>>>()
        });
        let files = scanned.into_iter().collect::<Result<Vec<_>, _>>()?;
        if files.len() != expected {
            // A job that panicked leaves its slot empty in the kernel pool.
            return Err(PackageError::Invalid(format!(
                "hashed {} of {expected} files; a hashing job stopped",
                files.len()
            )));
        }

        let build_id = req.build_id.unwrap_or_else(|| {
            let tag = req.target.tag();
            let mut parts: Vec<&[u8]> = vec![
                b"euc_package build id",
                req.product.as_bytes(),
                req.version.as_bytes(),
                tag.as_bytes(),
                req.profile.as_bytes(),
            ];
            for file in &files {
                parts.push(file.path.as_bytes());
                parts.push(&file.hash.0);
            }
            BuildId::from_digest(Digest::of_parts(parts))
        });
        let mpaks = files
            .iter()
            .filter(|file| file.role == FileRole::Package)
            .map(|file| MpakEntry {
                path: file.path.clone(),
                hash: file.hash,
                mount_priority: MpakEntry::BASE_PRIORITY,
                entitlement: None,
            })
            .collect();
        let mut mpak_roots = Vec::new();
        for file in files.iter().filter(|file| file.role == FileRole::Package) {
            let path = image.join(&file.path);
            let reader = euc_io::PackageReader::open(&path, euc_io::VerifyMode::Never)
                .map_err(|err| PackageError::Invalid(format!("{}: {err}", path.display())))?;
            let header = reader.header();
            mpak_roots.push(MpakRoot {
                path: file.path.clone(),
                root: Digest(header.merkle_root),
                signed: header.flags & euc_io::package::FLAG_SIGNED != 0,
                table_len: Some(header.table_len()),
            });
        }
        let registry = files
            .iter()
            .find(|file| file.role == FileRole::Registry)
            .map(|file| file.hash);
        let pso_payload = pso_entries_count.map(|entries| {
            let prefix = format!("{}/", layout.pso);
            let mut parts: Vec<&[u8]> = vec![b"euc_package pso payload"];
            for file in files.iter().filter(|file| file.role == FileRole::Pso) {
                parts.push(&file.path.as_bytes()[prefix.len()..]);
                parts.push(&file.hash.0);
            }
            PsoPayloadRef {
                dir: layout.pso.clone(),
                manifest: format!("{prefix}{PSO_MANIFEST_FILE}"),
                hash: Digest::of_parts(parts),
                entries,
                prewarm: true,
            }
        });
        Ok(PackageManifest {
            format: MANIFEST_FORMAT,
            product: req.product.clone(),
            version: req.version.clone(),
            build_id,
            profile: req.profile.clone(),
            shipping: req.shipping,
            target: req.target,
            cdc: self.params.clone(),
            executable: layout.executable.clone(),
            files,
            mpaks,
            mpak_roots,
            registry,
            pso_payload,
            notices: NoticesRef {
                text: join_rel(&layout.notices, NOTICES_TEXT_FILE),
                json: join_rel(&layout.notices, NOTICES_JSON_FILE),
                crates: req.notices.third_party().count() as u32,
                assets: req.notices.content.len() as u32,
            },
            symbols: None,
            manifest_hash: Digest::ZERO,
        })
    }
}

/// Whether a program that carries the content key `carried` may ship content signed with
/// `signing` (IO-37). `packaged`: the image holds a `.mpak`, which the pack signs.
fn check_content_key(
    carried: Option<&PublicKey>,
    signing: &PublicKey,
    packaged: bool,
    shipping: bool,
) -> Result<(), PackageError> {
    let refuse = |why: String| Err(PackageError::Invalid(why));
    match carried {
        None if shipping && packaged => refuse(format!(
            "the game carries no content key, so it would load content anyone changed: take it \
             with `desc.content_key = euc_client::content_key!();` and build with {CONTENT_KEY_ENV} \
             set (euc-package builds it so; for --binary, `euc-package content-key --key <file>` \
             prints the value)"
        )),
        None => Ok(()),
        Some(key) if key.as_bytes() != signing.as_bytes() => refuse(format!(
            "the game trusts content signed with key {}, but this pack signs with key {}: build it \
             with {CONTENT_KEY_ENV} for the key it is packed with",
            key.key_id(),
            signing.key_id()
        )),
        Some(key) if !packaged => refuse(format!(
            "the game trusts only a content package signed with key {}, but this pack holds no \
             .mpak: it would refuse its content folder. Pack the cook's content.mpak, or build \
             without {CONTENT_KEY_ENV}",
            key.key_id()
        )),
        Some(_) => Ok(()),
    }
}

fn join_rel(dir: &str, rel: &str) -> String {
    if dir.is_empty() {
        rel.to_string()
    } else {
        format!("{dir}/{rel}")
    }
}

/// Copies `source` to `image/rel`, refusing unsafe names and anything already there.
fn copy_in(image: &Path, source: &Path, rel: &str) -> Result<(), PackageError> {
    check_rel_path(rel)?;
    let target = image.join(rel);
    if target.exists() {
        return Err(PackageError::Invalid(format!(
            "two inputs both land at {rel}"
        )));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
    }
    std::fs::copy(source, &target).map_err(|err| PackageError::io(source, err))?;
    Ok(())
}

/// Whether a runtime file's name is a shared library's: `libfoo.so` or a versioned
/// `libfoo.so.1.2` (PKG-26).
fn is_shared_library_name(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.match_indices(".so").any(|(at, _)| {
        let rest = &name[at + 3..];
        at > 0
            && (rest.is_empty()
                || rest.strip_prefix('.').is_some_and(|version| {
                    version
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                }))
    })
}

fn write_in(image: &Path, rel: &str, bytes: &[u8]) -> Result<(), PackageError> {
    check_rel_path(rel)?;
    crate::write_atomic(&image.join(rel), bytes)
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_: &Path) -> bool {
    false
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), PackageError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|err| PackageError::io(path, err))
}

#[cfg(not(unix))]
fn set_executable(_: &Path) -> Result<(), PackageError> {
    Ok(())
}

fn info_plist(req: &PackRequest, binary: &str, bundle_id: &str) -> String {
    let mut entries = vec![
        ("CFBundleDevelopmentRegion", "en"),
        ("CFBundleExecutable", binary),
        ("CFBundleIdentifier", bundle_id),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleName", req.product.as_str()),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", req.version.as_str()),
        ("CFBundleVersion", req.version.as_str()),
        ("LSMinimumSystemVersion", "11.0"),
    ];
    if let Some(why) = &req.microphone_use {
        entries.push(("NSMicrophoneUsageDescription", why));
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in entries {
        out.push_str(&format!(
            "\t<key>{key}</key>\n\t<string>{}</string>\n",
            xml_escape(value)
        ));
    }
    out.push_str("\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n");
    out
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::chunk::tests::noise;

    #[test]
    fn shared_libraries_are_known_by_name() {
        for name in [
            "libgame.so",
            "lib/libfoo.so.1",
            "libfoo.so.1.2.3",
            "plugins/a.so",
        ] {
            assert!(is_shared_library_name(name), "{name}");
        }
        for name in [
            ".so",
            "libfoo.so.",
            "libfoo.so.x",
            "libfoo.solver",
            "foo.sox",
            "game",
        ] {
            assert!(!is_shared_library_name(name), "{name}");
        }
        assert!(is_shared_library_name("libso.solver.so"));
    }
    use crate::notices::{ContentNotice, CrateNotice};
    use crate::sign::SigningKey;
    use crate::symbols::SymbolsPolicy;
    use crate::target::Arch;
    use crate::KeyKind;

    /// A fresh folder under the system temp folder, unique to this process and `name`.
    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-package-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A key made for one test from a label; it is never written into the repo.
    pub(crate) fn test_key(kind: KeyKind, label: &str) -> SigningKey {
        SigningKey::from_seed(kind, Digest::of(label.as_bytes()).0)
    }

    /// A real `.mpak` holding one asset of `len` noise bytes, so packing can sign it.
    pub(crate) fn mpak(len: usize, seed: u64) -> Vec<u8> {
        let mut writer = euc_io::PackageWriter::new(seed.into(), 0);
        // As a release cook writes it: signing needs the block hash table (IO-25).
        writer.set_block_leaves(true);
        writer
            .add(euc_io::PackageAsset {
                id: euc_asset_db::AssetId::from_path("fixture/noise.bin"),
                type_name: "file".into(),
                path: Some("fixture/noise.bin".into()),
                locality: 0,
                levels: vec![noise(len, seed)],
            })
            .unwrap();
        writer.finish().unwrap()
    }

    /// Fixture inputs under `dir/inputs`: a stand-in binary, cooked content with one `.mpak`
    /// and a registry, a PSO payload with three entries, and one crate and one asset notice.
    pub(crate) fn fixture_request(dir: &Path, target: PlatformTarget) -> PackRequest {
        let inputs = dir.join("inputs");
        let write = |rel: &str, bytes: &[u8]| {
            let path = inputs.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        };
        let mut binary = b"\x7fELF fixture binary, not a real program\n".to_vec();
        binary.extend(noise(200_000, 1));
        write("bin/fixture", &binary);
        write("content/base.mpak", &mpak(700_000, 2));
        write("content/game.mreg", b"registry");
        write("content/loose/readme.txt", b"loose cooked file\n");
        // An asset database sidecar, which the package leaves out.
        write("content/loose/readme.txt.meta", b"(id: \"fixture\")\n");
        write(
            "pso/pso_manifest.ron",
            b"[\n    (name: \"opaque\"),\n    (name: \"shadow\"),\n    (name: \"ui\"),\n]\n",
        );
        write("pso/blobs/opaque.mpso", &noise(4_000, 3));
        let notices = Notices::new(
            "fixture",
            vec![
                CrateNotice {
                    name: "fixture_game".into(),
                    version: "0.1.0".into(),
                    licence: "MIT OR Apache-2.0".into(),
                    first_party: true,
                    authors: Vec::new(),
                    text: None,
                },
                CrateNotice {
                    name: "tiny_dep".into(),
                    version: "1.2.3".into(),
                    licence: "MIT".into(),
                    first_party: false,
                    authors: vec!["A. Person".into()],
                    text: Some("MIT License\n\nPermission is hereby granted.\n".into()),
                },
            ],
            vec![ContentNotice {
                asset: "textures/grass".into(),
                licence: "CC0-1.0".into(),
                attribution: "Fixture texture".into(),
            }],
        )
        .unwrap();
        PackRequest {
            product: "fixture".into(),
            version: "0.1.0".into(),
            target,
            profile: "release".into(),
            shipping: false,
            build_id: None,
            executable: inputs.join("bin/fixture"),
            runtime_dir: None,
            content_dir: Some(inputs.join("content")),
            pso_dir: Some(inputs.join("pso")),
            notices,
            bundle_id: None,
            microphone_use: None,
            symbols: SymbolsPolicy::Unset,
        }
    }

    /// Packs the fixture for Linux into `dir/image` with a dev key.
    pub(crate) fn pack_fixture(dir: &Path) -> (PackedImage, SigningKey) {
        let target = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let request = fixture_request(dir, target);
        let key = test_key(KeyKind::Dev, "fixture");
        let packer = Packager::new(&PackageSettings {
            jobs: 2,
            chunk_avg_kib: 32,
            ..PackageSettings::default()
        })
        .unwrap();
        let image = packer
            .pack(
                &request,
                &dir.join("image"),
                &key,
                &CodeSignConfig::default(),
            )
            .unwrap();
        (image, key)
    }

    #[test]
    fn the_image_holds_every_input_and_a_valid_manifest() {
        let dir = temp_dir("pack");
        let (image, key) = pack_fixture(&dir);
        let paths: Vec<&str> = image
            .manifest
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect();
        assert_eq!(
            paths,
            [
                "NOTICES.txt",
                "content/base.mpak",
                "content/game.mreg",
                "content/loose/readme.txt",
                "fixture",
                "notices.json",
                "pso/blobs/opaque.mpso",
                "pso/pso_manifest.ron",
            ]
        );
        let manifest = &image.manifest;
        assert_eq!(manifest.executable, "fixture");
        assert!(manifest.file("fixture").unwrap().executable);
        assert_eq!(manifest.mpaks.len(), 1);
        assert_eq!(
            manifest.mpaks[0].mount_priority,
            crate::MpakEntry::BASE_PRIORITY
        );
        // The staged package is signed with the package key; the input is left unsigned.
        let vfs = euc_io::Vfs::new();
        let staged = dir.join("image").join("content/base.mpak");
        vfs.mount_package_verified(&staged, &key.verifying_key())
            .unwrap();
        assert!(vfs
            .mount_package_verified(&dir.join("inputs/content/base.mpak"), &key.verifying_key())
            .is_err());
        assert_eq!(manifest.registry, Some(Digest::of(b"registry")));
        let pso = manifest.pso_payload.as_ref().unwrap();
        assert_eq!((pso.entries, pso.dir.as_str()), (3, "pso"));
        assert_eq!((manifest.notices.crates, manifest.notices.assets), (1, 1));
        assert!(manifest.file("content/base.mpak").unwrap().chunks.len() > 1);
        let on_disk = std::fs::read(image.dir.join(MANIFEST_FILE)).unwrap();
        assert_eq!(on_disk, image.manifest_bytes);
        assert_eq!(
            PackageManifest::from_bytes(&on_disk).unwrap(),
            image.manifest
        );
        assert!(
            crate::verify_install(&image.dir, &[key.public_key()], crate::VerifyPolicy::DEV)
                .is_ok()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A content cook's output ships its package and notices; its reports stay behind.
    #[test]
    fn a_cook_output_ships_its_package_and_notices_without_its_reports() {
        let dir = temp_dir("pack-cooked");
        let target = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let mut request = fixture_request(&dir, target);
        let cooked = dir.join("cooked/pc-client");
        for (rel, bytes) in [
            ("content.mpak", mpak(50_000, 4)),
            ("manifest.ron", b"(assets: [])".to_vec()),
            ("licences.json", b"[]".to_vec()),
            ("licences.md", b"# Licence report".to_vec()),
            (
                "notices/fonts/OFL.txt",
                b"SIL Open Font License 1.1".to_vec(),
            ),
            ("notices/CREDITS.md", b"# Credits".to_vec()),
        ] {
            let path = cooked.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        request.content_dir = Some(cooked);
        let packer = Packager::new(&PackageSettings {
            jobs: 2,
            chunk_avg_kib: 32,
            ..PackageSettings::default()
        })
        .unwrap();
        let image = packer
            .pack(
                &request,
                &dir.join("image"),
                &test_key(KeyKind::Dev, "cooked"),
                &CodeSignConfig::default(),
            )
            .unwrap();
        let content: Vec<&str> = image
            .manifest
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|path| path.starts_with("content/"))
            .collect();
        assert_eq!(
            content,
            [
                "content/content.mpak",
                "content/notices/CREDITS.md",
                "content/notices/fonts/OFL.txt",
            ]
        );
        assert_eq!(image.manifest.mpaks.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn files_codesign_adds_to_a_bundle_are_in_the_manifest() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("pack-codesign");
        let tool = dir.join("fake-codesign");
        // Like codesign: writes the signature into the bundle named by the last argument.
        std::fs::write(
            &tool,
            "#!/bin/sh\nfor last; do :; done\nmkdir -p \"$last/Contents/_CodeSignature\"\nprintf sealed > \"$last/Contents/_CodeSignature/CodeResources\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Sideload);
        let request = fixture_request(&dir, mac);
        let config = CodeSignConfig {
            codesign: Some(tool),
            macos_identity: Some("Developer ID Application: Fixture".into()),
            ..CodeSignConfig::default()
        };
        let key = test_key(KeyKind::Dev, "codesign");
        let packed = Packager::new(&PackageSettings::default())
            .unwrap()
            .pack(&request, &dir.join("image"), &key, &config)
            .unwrap();
        assert!(matches!(
            packed.codesign.as_slice(),
            [
                CodeSignOutcome::Signed { .. },
                CodeSignOutcome::Skipped { .. }
            ]
        ));
        let signature = packed
            .manifest
            .file("fixture.app/Contents/_CodeSignature/CodeResources")
            .unwrap();
        assert_eq!(signature.role, FileRole::Bundle);
        assert_eq!(signature.hash, Digest::of(b"sealed"));
        crate::verify_install(&packed.dir, &[key.public_key()], crate::VerifyPolicy::DEV).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// TELE-06 review, F2: a Linux pack for a store says what it does about symbols even when
    /// it is not marked shipping; a sideload pack that is not shipping stays as built.
    #[test]
    fn a_store_pack_needs_a_symbols_choice_without_shipping() {
        let dir = temp_dir("pack-store-symbols");
        let packer = Packager::new(&PackageSettings::default()).unwrap();
        let key = test_key(KeyKind::Dev, "store-symbols");
        let steam = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Steam);
        let request = fixture_request(&dir, steam);
        assert!(!request.shipping);
        assert!(matches!(request.symbols, SymbolsPolicy::Unset));
        match packer.pack(
            &request,
            &dir.join("steam"),
            &key,
            &CodeSignConfig::default(),
        ) {
            Err(PackageError::Invalid(message)) => {
                assert_eq!(message, crate::symbols::NO_SYMBOLS_REFUSAL)
            }
            other => panic!("a store pack with no symbols choice was not refused: {other:?}"),
        }
        assert!(!dir.join("steam").exists());
        let sideload = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let request = fixture_request(&dir, sideload);
        packer
            .pack(
                &request,
                &dir.join("sideload"),
                &key,
                &CodeSignConfig::default(),
            )
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Adds `key` to the stand-in program, as a build with `EUC_CONTENT_KEY` carries it.
    fn carry_key(request: &PackRequest, key: &SigningKey) {
        let mut binary = std::fs::read(&request.executable).unwrap();
        binary.extend(crate::content_key_value(&key.public_key()).into_bytes());
        std::fs::write(&request.executable, binary).unwrap();
    }

    /// Packs the fixture, its program carrying `keys`, with `key`; `content` keeps its `.mpak`.
    fn pack_carrying(
        name: &str,
        keys: &[&SigningKey],
        key: &SigningKey,
        shipping: bool,
        content: bool,
    ) -> Result<PackedImage, String> {
        let dir = temp_dir(name);
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Sideload);
        let mut request = fixture_request(&dir, mac);
        request.shipping = shipping;
        request.bundle_id = Some("org.example.fixture".into());
        for key in keys {
            carry_key(&request, key);
        }
        if !content {
            std::fs::remove_file(dir.join("inputs/content/base.mpak")).unwrap();
        }
        let image = dir.join("image");
        let packed = Packager::new(&PackageSettings::default())
            .unwrap()
            .pack(&request, &image, key, &CodeSignConfig::default())
            .map_err(|err| err.to_string());
        assert_eq!(image.exists(), packed.is_ok(), "a refusal leaves nothing");
        let _ = std::fs::remove_dir_all(&dir);
        packed
    }

    /// IO-37: a program that trusts another key, or two, would refuse the content it ships with.
    #[test]
    fn a_pack_refuses_a_binary_that_trusts_another_key() {
        let key = test_key(KeyKind::Dev, "content-mine");
        let other = test_key(KeyKind::Dev, "content-other");
        let id = |key: &SigningKey| key.public_key().key_id();
        let packed = pack_carrying("content-key-mine", &[&key], &key, false, true).unwrap();
        assert_eq!(packed.content_key, Some(id(&key)));
        for keys in [&[&other][..], &[&key, &other][..]] {
            let err = pack_carrying("content-key-other", keys, &key, false, true).unwrap_err();
            assert!(
                err.contains(&id(&key)) && err.contains(&id(&other)),
                "{err}"
            );
        }
        // Without shipping a program with no key packs, and the pack says so.
        let packed = pack_carrying("content-key-none", &[], &key, false, true).unwrap();
        assert_eq!(packed.content_key, None);
    }

    /// IO-37: what ships checks its content.
    #[test]
    fn a_shipping_pack_with_packages_needs_a_content_key() {
        let key = test_key(KeyKind::Release, "content-ship");
        let err = pack_carrying("content-ship-none", &[], &key, true, true).unwrap_err();
        assert!(err.contains("carries no content key"), "{err}");
        assert!(err.contains("content_key!()"), "{err}");
        pack_carrying("content-ship-keyed", &[&key], &key, true, true).unwrap();
        // Loose content has no signature to check.
        pack_carrying("content-ship-loose", &[], &key, true, false).unwrap();
    }

    /// IO-37: a program with a key loads no folder, so a pack without a package cannot run.
    #[test]
    fn a_keyed_binary_without_a_package_is_refused() {
        let key = test_key(KeyKind::Dev, "content-loose");
        let err = pack_carrying("content-loose", &[&key], &key, false, false).unwrap_err();
        assert!(err.contains("holds no .mpak"), "{err}");
    }

    #[test]
    fn packing_refuses_dev_keys_for_shipping_and_existing_images() {
        let dir = temp_dir("pack-refuse");
        let target = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let mut request = fixture_request(&dir, target);
        let packer = Packager::new(&PackageSettings::default()).unwrap();
        let key = test_key(KeyKind::Dev, "refuse");
        std::fs::create_dir_all(dir.join("taken")).unwrap();
        assert!(packer
            .pack(
                &request,
                &dir.join("taken"),
                &key,
                &CodeSignConfig::default()
            )
            .is_err());
        request.shipping = true;
        assert!(matches!(
            packer.pack(
                &request,
                &dir.join("ship"),
                &key,
                &CodeSignConfig::default()
            ),
            Err(PackageError::DevKeyForShipping)
        ));
        assert!(!dir.join("ship").exists());
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Sideload);
        request.target = mac;
        let release = test_key(KeyKind::Release, "refuse-release");
        // A shipping program carries the key its content is signed with (IO-37).
        carry_key(&request, &release);
        assert!(packer
            .pack(
                &request,
                &dir.join("mac"),
                &release,
                &CodeSignConfig::default()
            )
            .is_err());
        assert!(!dir.join("mac").exists());
        request.bundle_id = Some("org.example.fixture".into());
        request.microphone_use = Some("Talk to your team".into());
        let packed = packer
            .pack(
                &request,
                &dir.join("mac"),
                &release,
                &CodeSignConfig::default(),
            )
            .unwrap();
        assert_eq!(
            packed.manifest.executable,
            "fixture.app/Contents/MacOS/fixture"
        );
        let plist =
            std::fs::read_to_string(dir.join("mac/fixture.app/Contents/Info.plist")).unwrap();
        assert!(plist.contains("<string>org.example.fixture</string>"));
        assert!(plist.contains(
            "<key>NSMicrophoneUsageDescription</key>\n\t<string>Talk to your team</string>"
        ));
        assert!(dir.join("mac").join(MANIFEST_FILE).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layouts_follow_each_os() {
        let linux = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let layout = Layout::for_target(&linux, "game", "game");
        assert_eq!(layout.executable, "game");
        assert_eq!(layout.content, "content");
        let windows = PlatformTarget::pc(PcOs::Windows, Arch::X86_64, PcStore::Sideload);
        assert_eq!(
            Layout::for_target(&windows, "game", "game").executable,
            "game.exe"
        );
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Sideload);
        let layout = Layout::for_target(&mac, "Game", "game");
        assert_eq!(layout.executable, "Game.app/Contents/MacOS/game");
        assert_eq!(layout.content, "Game.app/Contents/Resources/content");
        assert_eq!(layout.bundle.as_deref(), Some("Game.app"));
        assert_eq!(xml_escape("a<b>&\"c"), "a&lt;b&gt;&amp;&quot;c");
    }
}
