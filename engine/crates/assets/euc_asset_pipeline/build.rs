//! `cfg(import)`, `cfg(mesh)`, `cfg(remote)`, `cfg(sounds)` and `cfg(opus_encode)`: the `import`,
//! `mesh`, `remote`, `sounds` and `opus` features, on a target that builds the importers, opens sockets and links
//! libopus. A browser build (wasm32) reads only its cooked package, so it builds neither, and
//! their dependencies are native-only in `Cargo.toml`, whatever features a crate asks for
//! (APIPE-37); a browser decodes Opus with WebCodecs and encodes none (AUD-20). Cargo features
//! cannot depend on the target, so the code reads these instead.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(import)");
    println!("cargo::rustc-check-cfg=cfg(mesh)");
    println!("cargo::rustc-check-cfg=cfg(remote)");
    println!("cargo::rustc-check-cfg=cfg(sounds)");
    println!("cargo::rustc-check-cfg=cfg(opus_encode)");
    let browser = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "wasm32");
    if browser {
        return;
    }
    for feature in ["import", "mesh", "remote", "sounds"] {
        let var = format!("CARGO_FEATURE_{}", feature.to_uppercase());
        if std::env::var_os(var).is_some() {
            println!("cargo::rustc-cfg={feature}");
        }
    }
    if std::env::var_os("CARGO_FEATURE_OPUS").is_some() {
        println!("cargo::rustc-cfg=opus_encode");
    }
}
