//! Fits the LTC table to the engine's GGX lobe and writes it as Rust source (`ltc_fit`). From
//! `engine/`:
//!
//! ```text
//! cargo run -p euc_lighting --release --example fit_ltc -- crates/rendering/euc_lighting/src/ltc_table.rs
//! ```
//!
//! The whole fit takes about a minute in release on a few cores; the output is the same on
//! every machine.

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: fit_ltc <output path>");
        std::process::exit(2);
    };
    let table = euc_lighting::ltc_fit::fit_table();
    if let Err(e) = std::fs::write(&path, euc_lighting::ltc_fit::table_source(&table)) {
        eprintln!("writing {path}: {e}");
        std::process::exit(1);
    }
    println!("wrote {} cells to {path}", table.len());
}
