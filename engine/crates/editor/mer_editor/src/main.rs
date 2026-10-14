mod app;

fn main() {
    if let Err(err) = app::run() {
        eprintln!("mer_editor: {err}");
        std::process::exit(1);
    }
}
