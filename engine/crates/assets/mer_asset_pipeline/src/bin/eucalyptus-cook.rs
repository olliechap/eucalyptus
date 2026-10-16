//! `eucalyptus-cook`: the FBX import worker. More commands come with the cooker.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fbx-worker") => std::process::exit(mer_asset_pipeline::run_fbx_worker()),
        _ => {
            eprintln!("usage: eucalyptus-cook fbx-worker");
            std::process::exit(64);
        }
    }
}
