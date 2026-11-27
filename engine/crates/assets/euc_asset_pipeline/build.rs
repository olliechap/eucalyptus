//! `cfg(import)` and `cfg(mesh)`: the `import` and `mesh` features, on a target that builds the
//! importers. A browser build (wasm32) reads only its cooked package, so it builds neither, and
//! their dependencies are native-only in `Cargo.toml`, whatever features a crate asks for
//! (APIPE-37). Cargo features cannot depend on the target, so the code reads these instead.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(import)");
    println!("cargo::rustc-check-cfg=cfg(mesh)");
    let browser = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "wasm32");
    if browser {
        return;
    }
    for feature in ["import", "mesh"] {
        let var = format!("CARGO_FEATURE_{}", feature.to_uppercase());
        if std::env::var_os(var).is_some() {
            println!("cargo::rustc-cfg={feature}");
        }
    }
}
