//! Platform code signing, through the platform's own tools.
//!
//! Windows binaries are signed with `signtool`, macOS bundles with `codesign` and notarised
//! with `xcrun notarytool` and `xcrun stapler`. Each step runs only when its tool and identity
//! are configured in the environment (never from the repo); otherwise it is skipped with a
//! message that says what to set. Linux has no platform code signing: the signed manifest
//! covers the binary there, as it does everywhere.
//!
//! Certificates stay in the OS certificate store or keychain. The environment names them; it
//! never holds a password or a private key.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::target::PcOs;
use crate::{PackageError, PlatformTarget};

/// Path to `signtool.exe`.
pub const ENV_SIGNTOOL: &str = "MER_SIGNTOOL";
/// SHA-1 thumbprint of the code-signing certificate in the Windows certificate store.
pub const ENV_SIGNTOOL_CERT: &str = "MER_SIGNTOOL_CERT_SHA1";
/// RFC 3161 timestamp server for `signtool /tr`.
pub const ENV_SIGNTOOL_TIMESTAMP: &str = "MER_SIGNTOOL_TIMESTAMP_URL";
/// Path to `codesign`.
pub const ENV_CODESIGN: &str = "MER_CODESIGN";
/// The keychain identity, such as `Developer ID Application: Studio (TEAMID)`.
pub const ENV_CODESIGN_IDENTITY: &str = "MER_CODESIGN_IDENTITY";
/// Path to `xcrun`, for `notarytool` and `stapler`.
pub const ENV_XCRUN: &str = "MER_XCRUN";
/// The `notarytool` keychain profile that holds the notary credentials.
pub const ENV_NOTARY_PROFILE: &str = "MER_NOTARY_PROFILE";

/// Which platform signing tools are configured.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeSignConfig {
    pub signtool: Option<PathBuf>,
    pub windows_cert_sha1: Option<String>,
    pub timestamp_url: Option<String>,
    pub codesign: Option<PathBuf>,
    pub macos_identity: Option<String>,
    pub xcrun: Option<PathBuf>,
    pub notary_profile: Option<String>,
}

impl CodeSignConfig {
    /// From the `MER_*` variables above. Unset or empty variables leave a step unconfigured.
    pub fn from_env() -> Self {
        let text = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let path = |name: &str| text(name).map(PathBuf::from);
        Self {
            signtool: path(ENV_SIGNTOOL),
            windows_cert_sha1: text(ENV_SIGNTOOL_CERT),
            timestamp_url: text(ENV_SIGNTOOL_TIMESTAMP),
            codesign: path(ENV_CODESIGN),
            macos_identity: text(ENV_CODESIGN_IDENTITY),
            xcrun: path(ENV_XCRUN),
            notary_profile: text(ENV_NOTARY_PROFILE),
        }
    }
}

/// What one signing step did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeSignOutcome {
    Signed { tool: String, what: Vec<String> },
    Skipped { step: String, reason: String },
}

/// Signs the binaries of a staged image before its manifest is written, so the manifest
/// hashes the signed bytes. `executables` are image-relative paths; `bundle` is the macOS
/// `.app` folder when there is one.
pub fn sign_image(
    config: &CodeSignConfig,
    target: &PlatformTarget,
    image: &Path,
    executables: &[String],
    bundle: Option<&str>,
) -> Result<Vec<CodeSignOutcome>, PackageError> {
    match target.os() {
        PcOs::Linux => Ok(vec![CodeSignOutcome::Skipped {
            step: "code signing".into(),
            reason: "Linux has no platform code signing; the signed manifest covers the binary"
                .into(),
        }]),
        PcOs::Windows => Ok(vec![sign_windows(config, image, executables)?]),
        PcOs::Macos => {
            let what = bundle
                .map(str::to_string)
                .unwrap_or_else(|| executables.first().cloned().unwrap_or_default());
            let signed = sign_macos(config, image, &what)?;
            let notarised = match (&signed, bundle) {
                (CodeSignOutcome::Signed { .. }, Some(bundle)) => {
                    notarise_macos(config, image, bundle)?
                }
                _ => CodeSignOutcome::Skipped {
                    step: "notarisation".into(),
                    reason: "notarisation needs a signed .app bundle".into(),
                },
            };
            Ok(vec![signed, notarised])
        }
    }
}

fn skipped(step: &str, missing: &[&str]) -> CodeSignOutcome {
    CodeSignOutcome::Skipped {
        step: step.into(),
        reason: format!("not configured; set {}", missing.join(" and ")),
    }
}

fn sign_windows(
    config: &CodeSignConfig,
    image: &Path,
    executables: &[String],
) -> Result<CodeSignOutcome, PackageError> {
    let (Some(tool), Some(cert)) = (&config.signtool, &config.windows_cert_sha1) else {
        return Ok(skipped("signtool", &[ENV_SIGNTOOL, ENV_SIGNTOOL_CERT]));
    };
    let mut args: Vec<OsString> = vec![
        "sign".into(),
        "/fd".into(),
        "SHA256".into(),
        "/sha1".into(),
        cert.into(),
    ];
    if let Some(url) = &config.timestamp_url {
        args.extend(["/tr".into(), url.into(), "/td".into(), "SHA256".into()]);
    }
    args.extend(
        executables
            .iter()
            .map(|rel| image.join(rel).into_os_string()),
    );
    crate::tool::run(tool.as_os_str(), &args, Some(image))?;
    Ok(CodeSignOutcome::Signed {
        tool: "signtool".into(),
        what: executables.to_vec(),
    })
}

fn sign_macos(
    config: &CodeSignConfig,
    image: &Path,
    what: &str,
) -> Result<CodeSignOutcome, PackageError> {
    let (Some(tool), Some(identity)) = (&config.codesign, &config.macos_identity) else {
        return Ok(skipped("codesign", &[ENV_CODESIGN, ENV_CODESIGN_IDENTITY]));
    };
    let args: Vec<OsString> = vec![
        "--force".into(),
        "--timestamp".into(),
        "--options".into(),
        "runtime".into(),
        "--sign".into(),
        identity.into(),
        image.join(what).into_os_string(),
    ];
    crate::tool::run(tool.as_os_str(), &args, Some(image))?;
    Ok(CodeSignOutcome::Signed {
        tool: "codesign".into(),
        what: vec![what.to_string()],
    })
}

/// Submits a zip of the signed bundle to the notary service, waits, then staples the ticket
/// to the bundle. The zip is written beside the image and removed afterwards.
fn notarise_macos(
    config: &CodeSignConfig,
    image: &Path,
    bundle: &str,
) -> Result<CodeSignOutcome, PackageError> {
    let (Some(xcrun), Some(profile)) = (&config.xcrun, &config.notary_profile) else {
        return Ok(skipped("notarisation", &[ENV_XCRUN, ENV_NOTARY_PROFILE]));
    };
    let upload = crate::sibling(image, ".notarise.zip");
    zip_folder(&image.join(bundle), bundle, &upload)?;
    let submit: Vec<OsString> = vec![
        "notarytool".into(),
        "submit".into(),
        upload.clone().into_os_string(),
        "--keychain-profile".into(),
        profile.into(),
        "--wait".into(),
    ];
    let submitted = crate::tool::run(xcrun.as_os_str(), &submit, Some(image));
    let _ = std::fs::remove_file(&upload);
    submitted?;
    let staple: Vec<OsString> = vec![
        "stapler".into(),
        "staple".into(),
        image.join(bundle).into_os_string(),
    ];
    crate::tool::run(xcrun.as_os_str(), &staple, Some(image))?;
    Ok(CodeSignOutcome::Signed {
        tool: "notarytool".into(),
        what: vec![bundle.to_string()],
    })
}

/// A plain zip of one folder for the notary upload.
fn zip_folder(folder: &Path, prefix: &str, out: &Path) -> Result<(), PackageError> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let file = std::fs::File::create(out).map_err(|err| PackageError::io(out, err))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let zip_err = |err: zip::result::ZipError| PackageError::format("zip", err);
    for rel in crate::verify::files_under(folder)? {
        let source = folder.join(&rel);
        let executable = is_executable(&source);
        let options = SimpleFileOptions::default()
            .unix_permissions(if executable { 0o755 } else { 0o644 })
            .system(zip::System::Unix);
        zip.start_file(format!("{prefix}/{rel}"), options)
            .map_err(zip_err)?;
        let bytes = std::fs::read(&source).map_err(|err| PackageError::io(&source, err))?;
        zip.write_all(&bytes)
            .map_err(|err| PackageError::io(&source, err))?;
    }
    zip.finish().map_err(zip_err)?;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{Arch, PcStore};

    #[test]
    fn unconfigured_steps_are_skipped_with_what_to_set() {
        let config = CodeSignConfig::default();
        let image = std::env::temp_dir();
        let linux = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
        let outcomes = sign_image(&config, &linux, &image, &["game".into()], None).unwrap();
        assert!(matches!(&outcomes[..], [CodeSignOutcome::Skipped { .. }]));
        let windows = PlatformTarget::pc(PcOs::Windows, Arch::X86_64, PcStore::Steam);
        let outcomes = sign_image(&config, &windows, &image, &["game.exe".into()], None).unwrap();
        let [CodeSignOutcome::Skipped { reason, .. }] = &outcomes[..] else {
            panic!("{outcomes:?}");
        };
        assert!(reason.contains(ENV_SIGNTOOL) && reason.contains(ENV_SIGNTOOL_CERT));
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Steam);
        let outcomes = sign_image(&config, &mac, &image, &[], Some("Game.app")).unwrap();
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes
            .iter()
            .all(|outcome| matches!(outcome, CodeSignOutcome::Skipped { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn configured_tools_run_with_the_platform_arguments() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mer-package-codesign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let image = dir.join("image");
        std::fs::create_dir_all(image.join("Game.app/Contents/MacOS")).unwrap();
        std::fs::write(image.join("game.exe"), b"MZ").unwrap();
        std::fs::write(image.join("Game.app/Contents/MacOS/game"), b"\xcf\xfa").unwrap();
        // A stand-in tool that records its arguments, one call per line.
        let log = dir.join("calls.log");
        let tool = dir.join("fake-tool");
        std::fs::write(
            &tool,
            format!(
                "#!/bin/sh\necho \"$(basename \"$0\") $*\" >> '{}'\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = CodeSignConfig {
            signtool: Some(tool.clone()),
            windows_cert_sha1: Some("ABCDEF0123".into()),
            timestamp_url: Some("http://timestamp.invalid".into()),
            codesign: Some(tool.clone()),
            macos_identity: Some("Developer ID Application: Test".into()),
            xcrun: Some(tool.clone()),
            notary_profile: Some("notary-test".into()),
        };
        let windows = PlatformTarget::pc(PcOs::Windows, Arch::X86_64, PcStore::Sideload);
        let outcomes = sign_image(&config, &windows, &image, &["game.exe".into()], None).unwrap();
        assert!(matches!(&outcomes[..], [CodeSignOutcome::Signed { .. }]));
        let mac = PlatformTarget::pc(PcOs::Macos, Arch::Aarch64, PcStore::Sideload);
        let outcomes = sign_image(&config, &mac, &image, &[], Some("Game.app")).unwrap();
        assert!(outcomes
            .iter()
            .all(|outcome| matches!(outcome, CodeSignOutcome::Signed { .. })));
        let calls = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), 4, "{calls}");
        assert!(lines[0].starts_with(
            "fake-tool sign /fd SHA256 /sha1 ABCDEF0123 /tr http://timestamp.invalid /td SHA256 "
        ));
        assert!(lines[0].ends_with("image/game.exe"));
        assert!(lines[1].contains("--options runtime --sign Developer ID Application: Test"));
        assert!(lines[2].contains("notarytool submit") && lines[2].contains("--wait"));
        assert!(lines[3].contains("stapler staple") && lines[3].ends_with("Game.app"));
        assert!(!dir.join("image.notarise.zip").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
