//! PC store adapters behind one trait, [`StoreUploader`].
//!
//! `prepare` lays out what the store takes, with no network and no vendor tool: a sideload
//! zip, a Steam-class depot content folder with its build scripts, or the first-party chunk
//! depot. `upload` hands a prepared build to the store's own program, run as a separate
//! process. It runs only when that program's path and the account are configured in the
//! environment (never in the repo); otherwise it stops with a message that says what to set.
//! Upload never sets a build live: a person does that in the store's own tools.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::archive::{archive_stem, write_archive};
use crate::chunk::ChunkStore;
use crate::pack::PackedImage;
use crate::sign::PublicKey;
use crate::target::PcOs;
use crate::{
    verify_install, Digest, PackageError, PackageManifest, PcStore, VerifiedPackage, VerifyPolicy,
    INTEGRITY_FILE, MANIFEST_FILE, SIGNATURE_FILE,
};

/// Path to `steamcmd`.
pub const ENV_STEAMCMD: &str = "EUC_STEAMCMD";
/// The Steam account `steamcmd` logs in as. Its credentials stay in steamcmd's own cache.
pub const ENV_STEAM_LOGIN: &str = "EUC_STEAM_LOGIN";
/// A program that copies the first-party depot folder to the studio's object store.
pub const ENV_DEPOT_SYNC: &str = "EUC_DEPOT_SYNC";

/// A prepared store build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreBuild {
    pub store: PcStore,
    /// Everything for this store sits under here.
    pub root: PathBuf,
    /// The file the store's tool takes: the zip, the app build script, or the depot manifest.
    pub description: PathBuf,
    pub manifest_hash: Digest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadOutcome {
    Uploaded { tool: String },
    Skipped { reason: String },
}

/// One PC store. Implementations stay thin; vendor programs do the uploading.
pub trait StoreUploader {
    fn store(&self) -> PcStore;
    /// Lays out the store's content and build description under `out`.
    fn prepare(&self, image: &PackedImage, out: &Path) -> Result<StoreBuild, PackageError>;
    /// Hands the build to the store's tool when it is configured.
    fn upload(&self, build: &StoreBuild) -> Result<UploadOutcome, PackageError>;
}

/// The signed desktop archive. There is nothing to upload; people hand it out.
pub struct Sideload;

impl StoreUploader for Sideload {
    fn store(&self) -> PcStore {
        PcStore::Sideload
    }

    fn prepare(&self, image: &PackedImage, out: &Path) -> Result<StoreBuild, PackageError> {
        let path = out.join(format!("{}.zip", archive_stem(&image.manifest)));
        write_archive(&image.dir, &image.manifest, &path)?;
        Ok(StoreBuild {
            store: PcStore::Sideload,
            root: out.to_path_buf(),
            description: path,
            manifest_hash: image.manifest.manifest_hash,
        })
    }

    fn upload(&self, _: &StoreBuild) -> Result<UploadOutcome, PackageError> {
        Ok(UploadOutcome::Skipped {
            reason: "a sideload archive has no store; share the zip".into(),
        })
    }
}

/// Store ids for a Steam-class store. App and depot ids are public, so this file may live in
/// the game's folder; the account and its credentials never do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamConfig {
    pub app_id: u32,
    /// One depot per operating system.
    pub depots: Vec<SteamDepot>,
    /// Build description shown in the store's build list. Defaults to product, version and
    /// build id.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamDepot {
    pub os: PcOs,
    pub depot_id: u32,
}

impl SteamConfig {
    pub fn load(path: &Path) -> Result<Self, PackageError> {
        let text = std::fs::read_to_string(path).map_err(|err| PackageError::io(path, err))?;
        ron::from_str(&text).map_err(|err| PackageError::format(path.display().to_string(), err))
    }
}

/// A Steam-class store through SteamPipe: a depot content folder (the signed install image)
/// and the `app_build` and `depot_build` scripts `steamcmd +run_app_build` reads.
pub struct SteamPipe {
    pub config: SteamConfig,
    pub steamcmd: Option<PathBuf>,
    pub login: Option<String>,
}

impl SteamPipe {
    /// Tool path and login from `EUC_STEAMCMD` and `EUC_STEAM_LOGIN`.
    pub fn from_env(config: SteamConfig) -> Self {
        let text = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        Self {
            config,
            steamcmd: text(ENV_STEAMCMD).map(PathBuf::from),
            login: text(ENV_STEAM_LOGIN),
        }
    }
}

impl StoreUploader for SteamPipe {
    fn store(&self) -> PcStore {
        PcStore::Steam
    }

    fn prepare(&self, image: &PackedImage, out: &Path) -> Result<StoreBuild, PackageError> {
        let manifest = &image.manifest;
        let os = manifest.target.os();
        let depot = self
            .config
            .depots
            .iter()
            .find(|depot| depot.os == os)
            .ok_or_else(|| {
                PackageError::Invalid(format!("the Steam config has no depot for {}", os.as_str()))
            })?;
        let root = out.join(format!("steam-{}", archive_stem(manifest)));
        if root.exists() {
            return Err(PackageError::Invalid(format!(
                "{} already exists",
                root.display()
            )));
        }
        copy_image(image, &root.join("content"))?;
        let scripts = root.join("scripts");
        let output = root.join("output");
        std::fs::create_dir_all(&output).map_err(|err| PackageError::io(&output, err))?;
        let description = self.config.description.clone().unwrap_or_else(|| {
            format!(
                "{} {} build {} manifest {}",
                manifest.product,
                manifest.version,
                manifest.build_id,
                manifest.manifest_hash.short()
            )
        });
        let depot_script = format!("depot_build_{}.vdf", depot.depot_id);
        let app_script = format!("app_build_{}.vdf", self.config.app_id);
        let app = format!(
            "\"AppBuild\"\n{{\n\t\"AppID\"\t\"{}\"\n\t\"Desc\"\t\"{}\"\n\t\"BuildOutput\"\t\"../output/\"\n\t\"ContentRoot\"\t\"../content/\"\n\t\"SetLive\"\t\"\"\n\t\"Preview\"\t\"0\"\n\t\"Depots\"\n\t{{\n\t\t\"{}\"\t\"{}\"\n\t}}\n}}\n",
            self.config.app_id,
            vdf_escape(&description),
            depot.depot_id,
            depot_script
        );
        let depot_text = format!(
            "\"DepotBuild\"\n{{\n\t\"DepotID\"\t\"{}\"\n\t\"FileMapping\"\n\t{{\n\t\t\"LocalPath\"\t\"*\"\n\t\t\"DepotPath\"\t\".\"\n\t\t\"Recursive\"\t\"1\"\n\t}}\n}}\n",
            depot.depot_id
        );
        crate::write_atomic(&scripts.join(&app_script), app.as_bytes())?;
        crate::write_atomic(&scripts.join(&depot_script), depot_text.as_bytes())?;
        Ok(StoreBuild {
            store: PcStore::Steam,
            root,
            description: scripts.join(app_script),
            manifest_hash: manifest.manifest_hash,
        })
    }

    fn upload(&self, build: &StoreBuild) -> Result<UploadOutcome, PackageError> {
        let (Some(tool), Some(login)) = (&self.steamcmd, &self.login) else {
            return Ok(UploadOutcome::Skipped {
                reason: format!(
                    "steamcmd is not configured; set {ENV_STEAMCMD} and {ENV_STEAM_LOGIN} to upload {}",
                    build.description.display()
                ),
            });
        };
        let script = build
            .description
            .canonicalize()
            .map_err(|err| PackageError::io(&build.description, err))?;
        let args: Vec<OsString> = vec![
            "+login".into(),
            login.into(),
            "+run_app_build".into(),
            script.into_os_string(),
            "+quit".into(),
        ];
        crate::tool::run(tool.as_os_str(), &args, Some(&build.root))?;
        Ok(UploadOutcome::Uploaded {
            tool: "steamcmd".into(),
        })
    }
}

/// The studio's own launcher: a content-addressed chunk depot (`chunks/aa/bb/<hex>`) shared by
/// every build, with each build's signed manifest under `builds/<product>/<build id>/`.
pub struct FirstPartyDepot {
    pub sync: Option<PathBuf>,
}

impl FirstPartyDepot {
    pub fn from_env() -> Self {
        Self {
            sync: std::env::var(ENV_DEPOT_SYNC)
                .ok()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        }
    }

    /// Where a build's manifest lives inside a depot.
    pub fn build_dir(depot: &Path, manifest: &PackageManifest) -> PathBuf {
        depot
            .join("builds")
            .join(&manifest.product)
            .join(manifest.build_id.to_hex())
    }
}

impl StoreUploader for FirstPartyDepot {
    fn store(&self) -> PcStore {
        PcStore::FirstParty
    }

    fn prepare(&self, image: &PackedImage, out: &Path) -> Result<StoreBuild, PackageError> {
        let depot = out.join("depot");
        let store = ChunkStore::open(&depot, image.manifest.cdc.clone())?;
        for file in &image.manifest.files {
            let chunks = store.ingest_file(&image.dir.join(&file.path))?;
            if chunks != file.chunks {
                return Err(PackageError::FileMismatch(file.path.clone()));
            }
        }
        let build = Self::build_dir(&depot, &image.manifest);
        crate::write_atomic(&build.join(MANIFEST_FILE), &image.manifest_bytes)?;
        crate::write_atomic(&build.join(SIGNATURE_FILE), &image.signature)?;
        crate::write_atomic(&build.join(INTEGRITY_FILE), &image.integrity)?;
        Ok(StoreBuild {
            store: PcStore::FirstParty,
            root: depot,
            description: build.join(MANIFEST_FILE),
            manifest_hash: image.manifest.manifest_hash,
        })
    }

    fn upload(&self, build: &StoreBuild) -> Result<UploadOutcome, PackageError> {
        let Some(sync) = &self.sync else {
            return Ok(UploadOutcome::Skipped {
                reason: format!(
                    "no depot sync program is configured; set {ENV_DEPOT_SYNC} to copy {} to the object store",
                    build.root.display()
                ),
            });
        };
        crate::tool::run(sync.as_os_str(), &[build.root.as_os_str()], None)?;
        Ok(UploadOutcome::Uploaded {
            tool: sync.display().to_string(),
        })
    }
}

/// Installs a build from a first-party depot into `dest` (which must not exist): checks the
/// signed manifest, rebuilds every file from its chunks, then verifies the whole install.
pub fn install_from_depot(
    depot: &Path,
    build_dir: &Path,
    dest: &Path,
    trusted: &[PublicKey],
    policy: VerifyPolicy,
) -> Result<VerifiedPackage, PackageError> {
    if dest.exists() {
        return Err(PackageError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    let read = |name: &str| {
        let path = build_dir.join(name);
        std::fs::read(&path).map_err(|err| PackageError::io(&path, err))
    };
    let manifest_bytes = read(MANIFEST_FILE)?;
    let signature = read(SIGNATURE_FILE)?;
    let verified = crate::verify::verify_manifest(&manifest_bytes, &signature, trusted, policy)?;
    let store = ChunkStore::open(depot, verified.manifest.cdc.clone())?;
    let staging = crate::sibling(dest, ".installing");
    let _ = std::fs::remove_dir_all(&staging);
    let result = (|| {
        for file in &verified.manifest.files {
            let target = staging.join(&file.path);
            store.restore_file(&file.chunks, file.hash, file.size, &target)?;
            #[cfg(unix)]
            if file.executable {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                    .map_err(|err| PackageError::io(&target, err))?;
            }
        }
        crate::write_atomic(&staging.join(MANIFEST_FILE), &manifest_bytes)?;
        crate::write_atomic(&staging.join(SIGNATURE_FILE), &signature)?;
        std::fs::rename(&staging, dest).map_err(|err| PackageError::io(dest, err))?;
        verify_install(dest, trusted, policy)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Copies the listed files of a signed image, plus its manifest and signature, into `dest`.
fn copy_image(image: &PackedImage, dest: &Path) -> Result<(), PackageError> {
    let names = image
        .manifest
        .files
        .iter()
        .map(|file| file.path.as_str())
        .chain([MANIFEST_FILE, SIGNATURE_FILE, INTEGRITY_FILE]);
    for rel in names {
        let source = image.dir.join(rel);
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
        }
        std::fs::copy(&source, &target).map_err(|err| PackageError::io(&source, err))?;
    }
    Ok(())
}

fn vdf_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r', '\t'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::verify_archive;
    use crate::codesign::CodeSignConfig;
    use crate::pack::tests::{fixture_request, pack_fixture, temp_dir};
    use crate::pack::Packager;
    use crate::plan::PatchPlan;
    use crate::settings::PackageSettings;

    fn chunk_files(depot: &Path) -> usize {
        crate::verify::files_under(&depot.join("chunks"))
            .unwrap()
            .len()
    }

    #[test]
    fn the_first_party_depot_is_content_addressed_and_installs_back() {
        let dir = temp_dir("store-depot");
        let (image, key) = pack_fixture(&dir);
        let out = dir.join("out");
        let depot = FirstPartyDepot { sync: None };
        let build = depot.prepare(&image, &out).unwrap();
        assert_eq!(build.store, PcStore::FirstParty);
        assert_eq!(build.root, out.join("depot"));
        let build_dir = out
            .join("depot/builds/fixture")
            .join(image.manifest.build_id.to_hex());
        assert_eq!(build.description, build_dir.join(MANIFEST_FILE));
        assert_eq!(
            std::fs::read(build_dir.join(MANIFEST_FILE)).unwrap(),
            image.manifest_bytes
        );
        assert_eq!(
            std::fs::read(build_dir.join(SIGNATURE_FILE)).unwrap(),
            image.signature
        );
        let mut distinct = std::collections::BTreeSet::new();
        for file in &image.manifest.files {
            for chunk in &file.chunks {
                let hex = chunk.hash.to_hex();
                let path = out
                    .join("depot/chunks")
                    .join(&hex[..2])
                    .join(&hex[2..4])
                    .join(&hex);
                assert!(path.is_file(), "{hex}");
                distinct.insert(chunk.hash);
            }
        }
        assert_eq!(chunk_files(&build.root), distinct.len());
        assert_eq!(
            depot.upload(&build).unwrap(),
            UploadOutcome::Skipped {
                reason: format!(
                    "no depot sync program is configured; set {ENV_DEPOT_SYNC} to copy {} to the object store",
                    build.root.display()
                )
            }
        );

        let trusted = [key.public_key()];
        let installed = dir.join("installed");
        let verified = install_from_depot(
            &build.root,
            &build_dir,
            &installed,
            &trusted,
            VerifyPolicy::DEV,
        )
        .unwrap();
        assert_eq!(verified.manifest, image.manifest);
        assert_eq!(
            std::fs::read(installed.join("content/base.mpak")).unwrap(),
            std::fs::read(image.dir.join("content/base.mpak")).unwrap()
        );
        assert!(install_from_depot(
            &build.root,
            &build_dir,
            &installed,
            &trusted,
            VerifyPolicy::DEV
        )
        .is_err());
        assert!(install_from_depot(
            &build.root,
            &build_dir,
            &dir.join("strict"),
            &trusted,
            VerifyPolicy::STRICT
        )
        .is_err());
        assert!(!dir.join("strict").exists());

        // A second build that shares most content adds only its new chunks.
        let before = chunk_files(&build.root);
        let second = dir.join("second");
        let request = fixture_request(&second, image.manifest.target);
        std::fs::write(
            second.join("inputs/content/loose/readme.txt"),
            b"changed loose file\n",
        )
        .unwrap();
        let packer = Packager::new(&PackageSettings {
            jobs: 1,
            chunk_avg_kib: 32,
            ..PackageSettings::default()
        })
        .unwrap();
        let next = packer
            .pack(
                &request,
                &second.join("image"),
                &key,
                &CodeSignConfig::default(),
            )
            .unwrap();
        assert_ne!(next.manifest.build_id, image.manifest.build_id);
        let plan = PatchPlan::plan(Some(&image.manifest), &next.manifest).unwrap();
        assert_eq!(plan.download.len(), 1);
        let again = depot.prepare(&next, &out).unwrap();
        assert_eq!(again.root, build.root);
        assert_eq!(chunk_files(&build.root), before + 1);
        assert!(FirstPartyDepot::build_dir(&build.root, &image.manifest).is_dir());
        assert!(FirstPartyDepot::build_dir(&build.root, &next.manifest).is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_chunk_stops_the_install_and_leaves_nothing() {
        let dir = temp_dir("store-corrupt");
        let (image, key) = pack_fixture(&dir);
        let out = dir.join("out");
        let build = FirstPartyDepot { sync: None }
            .prepare(&image, &out)
            .unwrap();
        let chunk = &image.manifest.file("content/base.mpak").unwrap().chunks[1];
        let store = ChunkStore::open(&build.root, image.manifest.cdc.clone()).unwrap();
        std::fs::write(store.chunk_path(&chunk.hash), b"not the chunk").unwrap();
        let build_dir = FirstPartyDepot::build_dir(&build.root, &image.manifest);
        let dest = dir.join("installed");
        assert!(matches!(
            install_from_depot(
                &build.root,
                &build_dir,
                &dest,
                &[key.public_key()],
                VerifyPolicy::DEV
            ),
            Err(PackageError::Chunk(_))
        ));
        assert!(!dest.exists());
        assert!(!crate::sibling(&dest, ".installing").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn steam_config() -> SteamConfig {
        ron::from_str(
            "(app_id: 480, depots: [(os: Linux, depot_id: 481), (os: Windows, depot_id: 482)])",
        )
        .unwrap()
    }

    #[test]
    fn steam_builds_get_a_content_folder_and_build_scripts() {
        let dir = temp_dir("store-steam");
        let (image, _) = pack_fixture(&dir);
        let out = dir.join("out");
        let steam = SteamPipe {
            config: steam_config(),
            steamcmd: None,
            login: None,
        };
        let build = steam.prepare(&image, &out).unwrap();
        let root = out.join("steam-fixture-0.1.0-linux-x86_64");
        assert_eq!(build.root, root);
        assert_eq!(build.description, root.join("scripts/app_build_480.vdf"));
        for file in &image.manifest.files {
            assert_eq!(
                std::fs::read(root.join("content").join(&file.path)).unwrap(),
                std::fs::read(image.dir.join(&file.path)).unwrap()
            );
        }
        assert!(root.join("content").join(MANIFEST_FILE).is_file());
        assert!(root.join("content").join(SIGNATURE_FILE).is_file());
        assert!(root.join("output").is_dir());
        let app = std::fs::read_to_string(&build.description).unwrap();
        assert!(app.starts_with("\"AppBuild\"\n{\n\t\"AppID\"\t\"480\"\n"));
        assert!(app.contains("\t\"SetLive\"\t\"\"\n"));
        assert!(app.contains("\t\t\"481\"\t\"depot_build_481.vdf\"\n"));
        assert!(app.contains(&format!("build {}", image.manifest.build_id)));
        let depot = std::fs::read_to_string(root.join("scripts/depot_build_481.vdf")).unwrap();
        assert!(depot.contains("\t\"DepotID\"\t\"481\"\n"));
        assert!(depot.contains("\t\t\"LocalPath\"\t\"*\"\n"));
        assert!(!root.join("scripts/depot_build_482.vdf").exists());
        assert!(steam.prepare(&image, &out).is_err());

        match steam.upload(&build).unwrap() {
            UploadOutcome::Skipped { reason } => {
                assert!(reason.contains(ENV_STEAMCMD) && reason.contains(ENV_STEAM_LOGIN))
            }
            other => panic!("{other:?}"),
        }
        let mac_only = SteamPipe {
            config: SteamConfig {
                depots: vec![SteamDepot {
                    os: PcOs::Macos,
                    depot_id: 483,
                }],
                ..steam_config()
            },
            steamcmd: None,
            login: None,
        };
        assert!(mac_only.prepare(&image, &dir.join("other")).is_err());
        assert_eq!(
            vdf_escape("a \"b\"\\c\nd"),
            "a \\\"b\\\"\\\\c d".to_string()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_configured_steamcmd_gets_the_app_build_script() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("store-steamcmd");
        let (image, _) = pack_fixture(&dir);
        let log = dir.join("steamcmd.log");
        let tool = dir.join("fake-steamcmd");
        std::fs::write(
            &tool,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let steam = SteamPipe {
            config: steam_config(),
            steamcmd: Some(tool),
            login: Some("builder".into()),
        };
        let build = steam.prepare(&image, &dir.join("out")).unwrap();
        assert_eq!(
            steam.upload(&build).unwrap(),
            UploadOutcome::Uploaded {
                tool: "steamcmd".into()
            }
        );
        let args = std::fs::read_to_string(&log).unwrap();
        let script = build.description.canonicalize().unwrap();
        assert_eq!(
            args,
            format!(
                "+login\nbuilder\n+run_app_build\n{}\n+quit\n",
                script.display()
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sideload_writes_a_verified_zip_and_never_uploads() {
        let dir = temp_dir("store-sideload");
        let (image, key) = pack_fixture(&dir);
        let build = Sideload.prepare(&image, &dir.join("out")).unwrap();
        assert_eq!(
            build.description,
            dir.join("out/fixture-0.1.0-linux-x86_64.zip")
        );
        verify_archive(&build.description, &[key.public_key()], VerifyPolicy::DEV).unwrap();
        assert!(matches!(
            Sideload.upload(&build).unwrap(),
            UploadOutcome::Skipped { .. }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
