//! Compiles `src/where.c` by its absolute path, as a crate in the Cargo registry is compiled,
//! so `__FILE__` names the folder the crate sits in unless the plan's C flags map it.

fn main() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/where.c");
    println!("cargo:rerun-if-changed={}", source.display());
    cc::Build::new().file(source).compile("where");
}
