mod layers;

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("check-deps") => {
            let root = workspace_root();
            match layers::check_layers(&root) {
                Ok(()) => println!("layer check ok"),
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("Usage: cargo run -p xtask -- check-deps");
            eprintln!("Open the studio with: cargo run -p mer_editor");
            std::process::exit(2);
        }
    }
}

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
