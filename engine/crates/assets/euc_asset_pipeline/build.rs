//! `cfg(import)`, `cfg(mesh)` and `cfg(remote)`: the `import`, `mesh` and `remote` features, on
//! a target that builds the importers and opens sockets. A browser build (wasm32) reads only its cooked package, so it builds neither, and
//! their dependencies are native-only in `Cargo.toml`, whatever features a crate asks for
//! (APIPE-37). Cargo features cannot depend on the target, so the code reads these instead.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(import)");
    println!("cargo::rustc-check-cfg=cfg(mesh)");
    println!("cargo::rustc-check-cfg=cfg(remote)");
    let browser = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "wasm32");
    if browser {
        return;
    }
    for feature in ["import", "mesh", "remote"] {
        let var = format!("CARGO_FEATURE_{}", feature.to_uppercase());
        if std::env::var_os(var).is_some() {
            println!("cargo::rustc-cfg={feature}");
        }
    }
}
