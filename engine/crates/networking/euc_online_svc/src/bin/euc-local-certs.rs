//! `euc-local-certs`: the local kind cluster's CA and the services' certificate (ONLN-18;
//! reviews/onln18-plan-review.md, C16). `tools` builds only; it never ships and is for the local
//! cluster only: a deployment's certificates are a person's step (cert-manager, or the studio's
//! own CA).
//!
//! ```text
//! euc-local-certs ca <dir>                      # <dir>/ca.crt and <dir>/ca.key (0600)
//! euc-local-certs leaf <dir> <out> <name>...    # <out>.crt and <out>.key (0600), from <dir>'s CA
//! ```
//!
//! Each name is a DNS name or an IP address. `leaf` prints the certificate's SHA-256 fingerprint,
//! which a client sees after the services load it. No key is printed.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The local CA's subject. Fixed, so `leaf` can issue from the files `ca` wrote.
const CA_NAME: &str = "euc local cluster CA";

fn write(path: &Path, bytes: &str, mode: u32) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(bytes.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["ca", dir] => {
            let ca = euc_tls::LocalCa::new(CA_NAME).map_err(|e| e.to_string())?;
            let dir = Path::new(dir);
            write(&dir.join("ca.crt"), &ca.cert_pem, 0o644)?;
            write(&dir.join("ca.key"), &ca.key_pem, 0o600)?;
            println!(
                "euc-local-certs: CA written to {}",
                dir.join("ca.crt").display()
            );
            Ok(())
        }
        ["leaf", dir, out, names @ ..] if !names.is_empty() => {
            let dir = Path::new(dir);
            let ca = euc_tls::LocalCa::from_pem(
                CA_NAME,
                &read(&dir.join("ca.crt"))?,
                &read(&dir.join("ca.key"))?,
            )
            .map_err(|e| e.to_string())?;
            let leaf = ca.issue(names).map_err(|e| e.to_string())?;
            let info = euc_tls::AsyncTlsServer::from_pem(
                leaf.cert_pem.as_bytes(),
                leaf.key_pem.as_bytes(),
                &[],
            )
            .map_err(|e| e.to_string())?
            .info();
            write(Path::new(&format!("{out}.crt")), &leaf.cert_pem, 0o644)?;
            write(Path::new(&format!("{out}.key")), &leaf.key_pem, 0o600)?;
            println!("fingerprint {}", info.fingerprint_hex());
            Ok(())
        }
        _ => Err("usage: euc-local-certs ca <dir> | leaf <dir> <out> <name>...".into()),
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("euc-local-certs: {err}");
        std::process::exit(1);
    }
}
