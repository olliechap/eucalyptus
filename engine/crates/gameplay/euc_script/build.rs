//! Writes the build fingerprint a gameplay plugin must match before the host calls into it:
//! a hash of the compiler, target, profile, flags, this crate's features and the workspace's
//! dependency lock. Host and plugin link this crate, so a plugin built in the same way carries
//! the same value.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let mut hash = blake3::Hasher::new();
    hash.update(b"euc-plugin-fingerprint/1\n");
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
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let lock = manifest.join("../../../Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock.display());
    if let Ok(bytes) = std::fs::read(&lock) {
        hash.update(&bytes);
    }
    let bytes = hash.finalize();
    let list: Vec<String> = bytes.as_bytes().iter().map(|b| b.to_string()).collect();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("fingerprint.rs");
    std::fs::write(
        out,
        format!(
            "/// Hash of the toolchain, target, profile, flags, features and dependency lock.\n\
             pub const BUILD_FINGERPRINT: [u8; 32] = [{}];\n",
            list.join(", ")
        ),
    )
    .unwrap_or_else(|err| panic!("write fingerprint: {err}"));
}
