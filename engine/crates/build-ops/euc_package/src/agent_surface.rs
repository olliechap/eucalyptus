//! `package_*`: a sideload pack of a built game and a check of a packed image or archive
//! (PKG-02). It lives here behind the `tools` feature (PKG-12); `euc_engine_mcp` registers it.
//!
//! Packs are signed with a dev key this server makes the first time it packs and keeps in memory
//! only: no key is read from or written to the repository, and nothing uploads. `package_verify`
//! trusts that key, so it checks what this server packed.

use std::path::{Component, Path, PathBuf};

use crate::archive::{verify_archive, write_archive};
use crate::codesign::CodeSignConfig;
use crate::notices::{CrateNotice, Notices};
use crate::pack::{PackRequest, Packager};
use crate::settings::PackageSettings;
use crate::sign::SigningKey;
use crate::{verify_install, KeyKind, PcStore, PlatformTarget, VerifyPolicy};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

/// Where packs go unless `out` says otherwise, under the project root.
pub const PACKAGE_OUT_DIR: &str = ".eucalyptus/packages";

/// Packs and verifies sideload packages.
pub struct PackageSurface {
    root: PathBuf,
    key: Option<SigningKey>,
}

impl PackageSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            key: None,
        }
    }

    /// A project-relative path, refused when it leaves the project (PKG-20). Only plain names
    /// and `.` are accepted, `/`-separated: a root, a drive or UNC prefix, `..`, a `\` or a `:`
    /// (`C:x.exe`, `\Windows\x.exe`, `\\?\C:\x`) is refused on every OS, since on Windows each
    /// can resolve outside the project. What the path reaches through links must also be under
    /// the project root.
    fn path(&self, args: Args<'_>, key: &str) -> Result<Option<PathBuf>, ToolError> {
        let Some(rel) = args.str(key) else {
            return Ok(None);
        };
        let outside =
            || ToolError::invalid(format!("/{key}"), "expected a path inside the project");
        let rel_path = Path::new(rel);
        if rel.is_empty()
            || rel.contains(['\\', ':'])
            || !rel_path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(outside());
        }
        let path = self.root.join(rel_path);
        if !self.reaches_inside(&path) {
            return Err(outside());
        }
        Ok(Some(path))
    }

    /// Whether `path`, or the nearest folder above it that exists, resolves (through any links)
    /// to somewhere under the project root.
    fn reaches_inside(&self, path: &Path) -> bool {
        let Ok(root) = self.root.canonicalize() else {
            return false;
        };
        let mut at = Some(path);
        while let Some(p) = at {
            if let Ok(real) = p.canonicalize() {
                return real.starts_with(&root);
            }
            at = p.parent();
        }
        false
    }

    /// Makes the dev key on the first pack.
    fn key(&mut self) -> Result<(), ToolError> {
        if self.key.is_none() {
            self.key = Some(
                SigningKey::generate(KeyKind::Dev).map_err(|e| ToolError::failed(e.to_string()))?,
            );
        }
        Ok(())
    }

    fn pack(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let executable = self
            .path(args, "executable")?
            .ok_or_else(|| ToolError::invalid("/executable", "required"))?;
        if !executable.is_file() {
            return Err(ToolError::not_found(
                executable.display().to_string(),
                "Build the game first; `executable` is the built binary, relative to the project.",
            ));
        }
        let product = args.required_str("product")?.to_string();
        // The product names a folder under the packages folder and the archive in it, so it is
        // one plain path component: never empty, a separator, `.`, `..` or an absolute path,
        // any of which would take `out` and the removal below outside the project.
        let mut parts = Path::new(&product).components();
        if !matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        ) || product.contains(['/', '\\'])
        {
            return Err(ToolError::invalid(
                "/product",
                "expected a product name: one folder name, with no `/`, `\\`, `.` or `..`",
            ));
        }
        let version = args.str("version").unwrap_or("0.0.0").to_string();
        let out = self
            .path(args, "out")?
            .unwrap_or_else(|| self.root.join(PACKAGE_OUT_DIR).join(&product));
        if !out.starts_with(&self.root)
            || out.components().any(|c| matches!(c, Component::ParentDir))
            || !self.reaches_inside(&out)
        {
            return Err(ToolError::invalid(
                "/out",
                "expected a path inside the project",
            ));
        }
        let target = PlatformTarget::host(PcStore::Sideload).ok_or_else(|| {
            ToolError::failed("this machine is not a PC target packaging knows".to_string())
        })?;
        let notices = Notices::new(
            &product,
            vec![CrateNotice {
                name: product.clone(),
                version: version.clone(),
                licence: "UNLICENSED".into(),
                first_party: true,
                authors: Vec::new(),
                text: None,
            }],
            Vec::new(),
        )
        .map_err(|e| ToolError::failed(e.to_string()))?;
        let request = PackRequest {
            product: product.clone(),
            version,
            target,
            profile: "dev".into(),
            shipping: false,
            build_id: None,
            executable,
            runtime_dir: self.path(args, "runtime_dir")?,
            content_dir: self.path(args, "content_dir")?,
            pso_dir: None,
            notices,
            bundle_id: None,
            microphone_use: None,
            symbols: crate::symbols::SymbolsPolicy::Unset,
        };
        let packer = Packager::new(&PackageSettings::default())
            .map_err(|e| ToolError::failed(e.to_string()))?;
        let image_dir = out.join("image");
        let _ = std::fs::remove_dir_all(&image_dir);
        self.key()?;
        let key = self.key.as_ref().expect("made above");
        let image = packer
            .pack(&request, &image_dir, key, &CodeSignConfig::default())
            .map_err(|e| ToolError::failed(e.to_string()))?;
        let archive = write_archive(
            &image.dir,
            &image.manifest,
            &out.join(format!("{product}.zip")),
        )
        .map_err(|e| ToolError::failed(e.to_string()))?;
        // The binary's own GNU build-id (TELE-06): what a crash report from this build names
        // and what its symbols would be stored under. Absent for a binary that is not ELF.
        let executable_id = std::fs::read(image.dir.join(&image.manifest.executable))
            .ok()
            .and_then(|bytes| crate::symbols::build_id(&bytes).ok())
            .map(|id| id.to_string());
        let rel = |p: &Path| {
            p.strip_prefix(&self.root)
                .unwrap_or(p)
                .display()
                .to_string()
        };
        Ok(json!({
            "image": rel(&image.dir),
            "archive": rel(&archive.path),
            "archive_bytes": archive.bytes,
            "build_id": format!("{:?}", image.manifest.build_id),
            "executable_build_id": executable_id,
            "symbols": "not published: a dev pack ships the binary as built",
            "files": image.manifest.files.len(),
            "bytes": image.manifest.total_bytes(),
            "mpaks": image.manifest.mpak_roots.iter().map(|m| json!({
                "path": m.path, "root": m.root.to_hex(), "signed": m.signed
            })).collect::<Vec<_>>(),
            "key_id": key.public_key().key_id(),
        }))
    }

    fn verify(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = self
            .path(args, "path")?
            .ok_or_else(|| ToolError::invalid("/path", "required"))?;
        let trusted = match &self.key {
            Some(key) => vec![key.public_key()],
            None => {
                return Err(ToolError::not_found(
                    "package key",
                    "This server has not packed anything yet; package_pack signs with its key.",
                ))
            }
        };
        let result = if path.is_dir() {
            verify_install(&path, &trusted, VerifyPolicy::DEV)
        } else {
            verify_archive(&path, &trusted, VerifyPolicy::DEV)
        };
        Ok(match result {
            Ok(verified) => json!({
                "ok": true,
                "product": verified.manifest.product,
                "version": verified.manifest.version,
                "files": verified.manifest.files.len(),
                "key_id": verified.key.key_id(),
            }),
            Err(err) => json!({ "ok": false, "error": err.to_string() }),
        })
    }
}

impl AgentSurface for PackageSurface {
    fn namespace(&self) -> &'static str {
        "package"
    }

    fn summary(&self) -> &'static str {
        "Sideload packs of a built game, signed with a dev key made per server run, and checks of a packed image or archive."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "package_pack",
                "Pack a sideload build",
                "Packs a built game binary, with optional runtime files and cooked content, into a signed image and a zip for this machine's platform, under .eucalyptus/packages/<product> unless `out` says. Paths are relative to the project. `executable_build_id` is the binary's GNU build-id, which its crash reports name; a dev pack does not publish symbols or strip. Signed with a dev key this server made, never a key from the repository; nothing uploads.",
                Permission::AssetWrite,
            )
            .example("Pack a build", serde_json::json!({"executable": "target/release/harbour-run", "product": "Harbour Run"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "executable": { "type": "string" },
                    "product": { "type": "string" },
                    "version": { "type": "string" },
                    "runtime_dir": { "type": "string" },
                    "content_dir": { "type": "string" },
                    "out": { "type": "string" }
                },
                "required": ["executable", "product"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "package_verify",
                "Verify a package",
                "Checks a packed image folder or archive this server packed: the manifest signature with this server's key, the manifest hash, every file, and each .mpak through its Merkle root. `ok` is false with the reason when a check fails.",
                Permission::AssetRead,
            )
            .example("Check a package", serde_json::json!({"path": "build/package/harbour-run.mpak"}))
            .input(json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "package_pack" => self.pack(args)?,
            "package_verify" => self.verify(args)?,
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(ToolOutput::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    fn project(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("euc_pkg_surface_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("build")).unwrap();
        std::fs::write(root.join("build/game"), b"\x7fELF stand-in game\n").unwrap();
        std::fs::create_dir_all(root.join("cooked")).unwrap();
        std::fs::write(root.join("cooked/readme.txt"), b"loose cooked file").unwrap();
        root
    }

    #[test]
    fn pack_then_verify_then_tamper() {
        let root = project("pack");
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        let err = call(&mut registry, "package_verify", json!({ "path": "x" })).unwrap_err();
        assert!(err.to_string().contains("package_pack"), "{err}");
        let packed = call(
            &mut registry,
            "package_pack",
            json!({ "executable": "build/game", "product": "game", "version": "1.0.0", "content_dir": "cooked" }),
        )
        .unwrap();
        assert_eq!(packed["image"], ".eucalyptus/packages/game/image");
        assert!(packed["files"].as_u64().unwrap() >= 2, "{packed}");
        let image = call(
            &mut registry,
            "package_verify",
            json!({ "path": packed["image"] }),
        )
        .unwrap();
        assert_eq!(image["ok"], true, "{image}");
        assert_eq!(image["key_id"], packed["key_id"]);
        let archive = call(
            &mut registry,
            "package_verify",
            json!({ "path": packed["archive"] }),
        )
        .unwrap();
        assert_eq!(archive["ok"], true, "{archive}");
        let content = root.join(".eucalyptus/packages/game/image");
        let changed = walk(&content)
            .into_iter()
            .find(|p| p.ends_with("readme.txt"))
            .unwrap();
        std::fs::write(changed, b"changed").unwrap();
        let tampered = call(
            &mut registry,
            "package_verify",
            json!({ "path": packed["image"] }),
        )
        .unwrap();
        assert_eq!(tampered["ok"], false);
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    #[test]
    fn paths_stay_in_the_project() {
        let root = project("paths");
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        let err = call(
            &mut registry,
            "package_pack",
            json!({ "executable": "../outside", "product": "game" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("inside the project"), "{err}");
        let err = call(
            &mut registry,
            "package_pack",
            json!({ "executable": "build/missing", "product": "game" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("Build the game first"), "{err}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_product_cannot_leave_the_project() {
        let root = project("product");
        // A folder outside the project, shaped like a package's output, that must survive.
        let victim = std::env::temp_dir().join(format!("euc_pkg_victim_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&victim);
        std::fs::create_dir_all(victim.join("image")).unwrap();
        std::fs::write(victim.join("image/keep.txt"), b"keep").unwrap();
        let victim_name = victim.file_name().unwrap().to_str().unwrap().to_string();
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        // The packages folder is two below the project, so three `..` reach the temp folder.
        for product in [
            format!("../../../{victim_name}"),
            victim.to_str().unwrap().to_string(),
            "..".into(),
            ".".into(),
            String::new(),
            "a/b".into(),
            "a\\b".into(),
        ] {
            let err = call(
                &mut registry,
                "package_pack",
                json!({ "executable": "build/game", "product": product }),
            )
            .unwrap_err();
            assert!(
                err.to_string().contains("product name"),
                "{product:?}: {err}"
            );
        }
        assert!(
            victim.join("image/keep.txt").is_file(),
            "nothing outside the project was removed"
        );
        assert!(!victim.join(format!("{victim_name}.zip")).exists());
        assert!(
            !root.join(".eucalyptus/packages").exists(),
            "nothing was packed"
        );
        std::fs::remove_dir_all(&victim).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn packing_needs_asset_write() {
        let root = project("read_only");
        let mut registry = Registry::new(Grants::read_only());
        registry.register(PackageSurface::new(&root)).unwrap();
        let err = call(
            &mut registry,
            "package_pack",
            json!({ "executable": "build/game", "product": "game" }),
        )
        .unwrap_err();
        assert!(matches!(err, ToolError::PermissionDenied { .. }), "{err:?}");
        assert!(!root.join(".eucalyptus/packages").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// PKG-20: the paths Windows resolves outside the project are refused on every OS, for
    /// every path argument, before anything is read or packed.
    #[test]
    fn windows_style_paths_are_refused_everywhere() {
        let root = project("windows");
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        let windows = [
            r"C:x.exe",
            r"C:\Windows\System32\x.exe",
            r"C:/Windows/x.exe",
            r"\Windows\x.exe",
            r"/Windows/x.exe",
            r"\\?\C:\Windows\x.exe",
            r"\\.\C:\x.exe",
            r"\\server\share\x.exe",
            r"build\..\..\x.exe",
            r"build/..\..\x.exe",
            r"build\game",
            r"build/game:stream",
            "",
        ];
        for bad in windows {
            for (field, args) in [
                (
                    "executable",
                    json!({ "executable": bad, "product": "game" }),
                ),
                (
                    "content_dir",
                    json!({ "executable": "build/game", "product": "game", "content_dir": bad }),
                ),
                (
                    "runtime_dir",
                    json!({ "executable": "build/game", "product": "game", "runtime_dir": bad }),
                ),
                (
                    "out",
                    json!({ "executable": "build/game", "product": "game", "out": bad }),
                ),
            ] {
                let err = call(&mut registry, "package_pack", args).unwrap_err();
                assert!(
                    err.to_string().contains("inside the project"),
                    "{field} {bad:?}: {err}"
                );
            }
        }
        assert!(
            !root.join(".eucalyptus").exists(),
            "nothing was packed or keyed"
        );
        // Verify takes a path too: pack once so a key exists, then try the same inputs.
        call(
            &mut registry,
            "package_pack",
            json!({ "executable": "build/game", "product": "game" }),
        )
        .unwrap();
        for bad in windows {
            let err = call(&mut registry, "package_verify", json!({ "path": bad })).unwrap_err();
            assert!(
                err.to_string().contains("inside the project"),
                "{bad:?}: {err}"
            );
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// PKG-20: a link inside the project to a host file outside it is not packed.
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_not_packed() {
        let root = project("link");
        let host = std::env::temp_dir().join(format!("euc_pkg_host_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&host);
        std::fs::create_dir_all(&host).unwrap();
        std::fs::write(host.join("secret"), b"a host file").unwrap();
        std::os::unix::fs::symlink(host.join("secret"), root.join("build/linked")).unwrap();
        std::os::unix::fs::symlink(&host, root.join("cooked/linked")).unwrap();
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        for args in [
            json!({ "executable": "build/linked", "product": "game" }),
            json!({ "executable": "build/game", "product": "game", "content_dir": "cooked/linked" }),
            json!({ "executable": "build/game", "product": "game", "out": "cooked/linked/out" }),
        ] {
            let err = call(&mut registry, "package_pack", args.clone()).unwrap_err();
            assert!(
                err.to_string().contains("inside the project"),
                "{args}: {err}"
            );
        }
        assert!(!host.join("out").exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&host).unwrap();
    }

    /// PKG-21: a link inside a packed folder to a host file outside it fails the pack, and no
    /// copy of the host file is written; a link to a file inside the folder still packs.
    #[cfg(unix)]
    #[test]
    fn a_link_inside_a_packed_folder_stays_in_it() {
        let host = std::env::temp_dir().join(format!("euc_pkg_host21_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&host);
        std::fs::create_dir_all(&host).unwrap();
        let secret = b"a host file the agent must not pack";
        std::fs::write(host.join("secret"), secret).unwrap();
        for (folder, arg) in [("cooked", "content_dir"), ("runtime", "runtime_dir")] {
            let root = project(&format!("inner_{folder}"));
            std::fs::create_dir_all(root.join(folder).join("deep")).unwrap();
            std::os::unix::fs::symlink(host.join("secret"), root.join(folder).join("deep/x"))
                .unwrap();
            let mut registry = Registry::new(Grants::all());
            registry.register(PackageSurface::new(&root)).unwrap();
            let mut args = json!({ "executable": "build/game", "product": "game" });
            args[arg] = json!(folder);
            let err = call(&mut registry, "package_pack", args).unwrap_err();
            assert!(err.to_string().contains("outside"), "{arg}: {err}");
            let packages = root.join(".eucalyptus/packages");
            let leaked = packages.exists()
                && walk(&packages)
                    .iter()
                    .any(|p| std::fs::read(p).is_ok_and(|b| b == secret));
            assert!(!leaked, "{arg}: the host file was copied into the project");
            std::fs::remove_dir_all(&root).unwrap();
        }
        // A link that stays in the folder is packed as the file it names.
        let root = project("inner_ok");
        std::os::unix::fs::symlink(root.join("cooked/readme.txt"), root.join("cooked/alias"))
            .unwrap();
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        let packed = call(
            &mut registry,
            "package_pack",
            json!({ "executable": "build/game", "product": "game", "content_dir": "cooked" }),
        )
        .unwrap();
        let image = root.join(packed["image"].as_str().unwrap());
        let alias = walk(&image)
            .into_iter()
            .find(|p| p.ends_with("alias"))
            .unwrap();
        assert_eq!(std::fs::read(alias).unwrap(), b"loose cooked file");
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&host).unwrap();
    }

    /// PKG-22: a link to a folder inside a packed folder is refused by name, not listed as a
    /// file that then fails to copy.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_inside_a_packed_folder_is_refused_by_name() {
        let root = project("inner_dir_link");
        std::fs::create_dir_all(root.join("cooked/real")).unwrap();
        std::fs::write(root.join("cooked/real/a.txt"), b"a").unwrap();
        std::os::unix::fs::symlink(root.join("cooked/real"), root.join("cooked/again")).unwrap();
        let mut registry = Registry::new(Grants::all());
        registry.register(PackageSurface::new(&root)).unwrap();
        let err = call(
            &mut registry,
            "package_pack",
            json!({ "executable": "build/game", "product": "game", "content_dir": "cooked" }),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("again") && err.to_string().contains("link to a folder"),
            "{err}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
