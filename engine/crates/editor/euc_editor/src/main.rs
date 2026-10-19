//! `euc_editor`: opens the Eucalyptus studio on a project.
//!
//! ```text
//! cargo run -p euc_editor                    # the project around the current folder
//! cargo run -p euc_editor -- --root <folder> # another project
//! ```

mod app;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut root = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => root = args.next().map(std::path::PathBuf::from),
            "-h" | "--help" => {
                println!("Usage: euc_editor [--root <project folder>]");
                return;
            }
            other => {
                eprintln!("euc_editor: unknown argument `{other}`. Usage: euc_editor [--root <project folder>]");
                std::process::exit(2);
            }
        }
    }
    // The developer log on stderr, and the capture the Output log panel reads.
    euc_diagnostics::init_tracing();
    let root = root.unwrap_or_else(|| {
        let here = std::env::current_dir().unwrap_or_default();
        euc_editor::find_project_root(&here)
    });
    if let Err(err) = app::run(root) {
        eprintln!("euc_editor: {err}");
        std::process::exit(1);
    }
}
