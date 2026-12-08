//! Writes the build fingerprint a gameplay plugin must match before the host calls into it:
//! a hash of the compiler, target, profile, flags, this crate's features, the workspace's
//! dependency lock and the source of every engine crate (SCRIPT-29, SCRIPT-30). Host and
//! plugin link this crate, so a plugin built in the same way from the same engine source
//! carries the same value.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/engine_source.rs"]
mod engine_source;

fn main() {
    let mut hash = blake3::Hasher::new();
    hash.update(b"euc-plugin-fingerprint/2\n");
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    if let Ok(out) = Command::new(rustc).arg("-vV").output() {
        hash.update(&out.stdout);
    }
    for key in [
        "TARGET",
        "PROFILE",
        "OPT_LEVEL",
        "DEBUG",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_CFG_PANIC",
        "CARGO_CFG_TARGET_FEATURE",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
        hash.update(key.as_bytes());
        hash.update(b"=");
        hash.update(std::env::var(key).unwrap_or_default().as_bytes());
        hash.update(b"\n");
    }
    let mut features: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| k.starts_with("CARGO_FEATURE_"))
        .collect();
    features.sort();
    for f in features {
        hash.update(f.as_bytes());
        hash.update(b"\n");
    }
    let lock = building_lock();
    println!("cargo:rerun-if-changed={}", lock.display());
    if let Ok(bytes) = std::fs::read(&lock) {
        hash.update(&bytes);
    }
    let source = hash_engine_source();
    hash.update(&source);
    let bytes = hash.finalize();
    let list: Vec<String> = bytes.as_bytes().iter().map(|b| b.to_string()).collect();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("fingerprint.rs");
    std::fs::write(
        out,
        format!(
            "/// Hash of the toolchain, target, profile, flags, features, dependency lock and engine \
             source.\n\
             pub const BUILD_FINGERPRINT: [u8; 32] = [{}];\n\
             /// The engine source's own digest, part of [`BUILD_FINGERPRINT`] (SCRIPT-29).\n\
             #[allow(dead_code)]\n\
             pub(crate) const ENGINE_SOURCE_DIGEST: [u8; 32] = {:?};\n",
            list.join(", "),
            source
        ),
    )
    .unwrap_or_else(|err| panic!("write fingerprint: {err}"));
}

/// The `Cargo.lock` of the workspace being built (SCRIPT-13). A game that depends on the engine
/// by git builds this crate from a checkout whose own lock is the engine's at that `rev`, not the
/// game's resolved one, so the lock is found from the build's output folder instead: the nearest
/// folder above `OUT_DIR` (`<workspace>/target/<profile>/build/euc_script-*/out`) that holds a
/// `Cargo.lock`. Host and plugin built in one workspace find the same file. With a target folder
/// outside any workspace, it falls back to the lock beside this crate's checkout.
fn building_lock() -> PathBuf {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    if let Some(lock) = out
        .ancestors()
        .map(|dir| dir.join("Cargo.lock"))
        .find(|lock| lock.is_file())
    {
        return lock;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let fallback = manifest.join("../../../Cargo.lock");
    println!(
        "cargo:warning=euc_script: no Cargo.lock above the build's output folder; the plugin \
         fingerprint uses the engine checkout's lock ({}), which may not be the lock this \
         build resolved",
        fallback.display()
    );
    fallback
}

/// The digest of the engine's source (SCRIPT-29): every `euc_*` crate placed by the workspace
/// manifest three folders up (`engine/Cargo.toml`, in a path or git checkout alike), and any
/// crate they or this one link (SCRIPT-30). A walk that fails gives the digest of a failure marker and a warning,
/// so the build goes on and a plugin from a broken checkout is refused rather than trusted.
fn hash_engine_source() -> [u8; 32] {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let workspace = manifest_dir.join("../../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", workspace.display());
    let mut hash = blake3::Hasher::new();
    let walked = engine_source::engine_source(&workspace, &manifest_dir).and_then(|source| {
        engine_source::feed(&source, |bytes| {
            hash.update(bytes);
        })?;
        Ok(source)
    });
    match walked {
        Ok(source) => {
            for dir in &source.dirs {
                for name in ["Cargo.toml", "build.rs", "src"] {
                    let path: &Path = &dir.join(name);
                    if path.exists() {
                        println!("cargo:rerun-if-changed={}", path.display());
                    }
                }
            }
            if !source.missing.is_empty() {
                println!(
                    "cargo:warning=euc_script: the workspace manifest gives no path for {}; the \
                     plugin fingerprint covers their names, not their source",
                    source.missing.join(", ")
                );
            }
        }
        Err(err) => {
            // So a checkout repaired after a failed walk is read again (review L1).
            println!("cargo:rerun-if-changed={}", manifest_dir.display());
            hash = blake3::Hasher::new();
            hash.update(b"engine source unreadable\n");
            println!(
                "cargo:warning=euc_script: the plugin fingerprint could not read the engine \
                 source ({err}); plugins built elsewhere will be refused"
            );
        }
    }
    *hash.finalize().as_bytes()
}
