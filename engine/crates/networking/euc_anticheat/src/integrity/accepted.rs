//! Where a dedicated server finds the manifests it accepts, and how it reads them (PKG-13).
//!
//! Packaging places one `<id>.ron` per accepted client platform package in the server image, in
//! [`ACCEPTED_MANIFESTS_DIR`], and names that folder in the image's environment as
//! [`ACCEPTED_MANIFESTS_ENV`]. The server's launch code (`euc_anticheat_server`) reads the files;
//! this module only defines the names and turns the files' text into [`AcceptedManifests`], so
//! this crate still does no file IO. A client package carries its own manifest as
//! [`INTEGRITY_FILE`] at its root.

use super::manifest::{BuildDigest, BuildManifest, ManifestError};
use super::monitor::AcceptedManifests;

/// The environment variable a server image sets to the folder of its accepted manifests.
pub const ACCEPTED_MANIFESTS_ENV: &str = "EUC_ACCEPTED_MANIFESTS";
/// The folder inside the server image that holds the accepted manifests.
pub const ACCEPTED_MANIFESTS_DIR: &str = "/server/integrity";
/// A client package's own build manifest, at the package root beside its signed manifest. It is
/// not listed in the signed manifest (the manifest's build id would otherwise depend on it); a
/// tampered copy only makes that client's own attestation fail.
pub const INTEGRITY_FILE: &str = "integrity.ron";

/// Why a set of accepted manifest files was refused. Each names the file.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AcceptedError {
    #[error("no accepted manifests: a server that requires integrity needs at least one")]
    Empty,
    #[error("{file}: {error}")]
    Malformed { file: String, error: ManifestError },
    #[error("{file} is given twice")]
    DuplicateFile { file: String },
    #[error("{file} holds the same manifest ({id}) as {first}")]
    DuplicateManifest {
        file: String,
        first: String,
        id: BuildDigest,
    },
}

impl AcceptedManifests {
    /// The set of manifests in `files`, each `(file name, RON text)`. Files are taken in name
    /// order, so the file an error names does not depend on the order they were read in. Fails
    /// closed: an empty set, a malformed file, a file name given twice, or two files holding the
    /// same manifest. Two different builds (the old and the new one during a client patch) are
    /// not duplicates.
    pub fn from_ron_files(mut files: Vec<(String, String)>) -> Result<Self, AcceptedError> {
        if files.is_empty() {
            return Err(AcceptedError::Empty);
        }
        files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let mut out = Self::new();
        let mut firsts: Vec<(BuildDigest, String)> = Vec::new();
        for (index, (file, text)) in files.iter().enumerate() {
            if index > 0 && files[index - 1].0 == *file {
                return Err(AcceptedError::DuplicateFile { file: file.clone() });
            }
            let malformed = |error| AcceptedError::Malformed {
                file: file.clone(),
                error,
            };
            let manifest = BuildManifest::from_ron(text).map_err(malformed)?;
            let id = manifest.manifest_digest();
            if let Some((_, first)) = firsts.iter().find(|(seen, _)| *seen == id) {
                return Err(AcceptedError::DuplicateManifest {
                    file: file.clone(),
                    first: first.clone(),
                    id,
                });
            }
            out.insert(&manifest).map_err(malformed)?;
            firsts.push((id, file.clone()));
        }
        Ok(out)
    }
}
