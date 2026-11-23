//! Storage for a browser build (wasm32): every file is one entry in the page's local storage,
//! keyed by its path. Local storage is synchronous, so the blocking calls keep their shape, and
//! one `setItem` replaces an entry whole, so a write is atomic as the native one is. It lasts
//! until the player clears the site's data, and holds a few MiB per site: enough for settings
//! and saves, which are a few KiB each.
//!
//! An entry is the file's text after `t`, or, for bytes that are not UTF-8, base64 after `b`.

use std::path::{Path, PathBuf};

use super::{KnownDir, Loaded};
use crate::PlatformError;

/// Every entry's key starts with this, so the engine's entries stand apart from the page's own.
const PREFIX: &str = "euc:";

/// The folder `dir` for application `app`: a path that only names entries, such as
/// `/zomb/saves`.
pub fn known_dir(app: &str, dir: KnownDir) -> Result<PathBuf, PlatformError> {
    let name = match dir {
        KnownDir::Saves => "saves",
        KnownDir::Screenshots => "screenshots",
        KnownDir::Cache => "cache",
        KnownDir::Config => "config",
        KnownDir::Logs => "logs",
        KnownDir::Temp => "temp",
    };
    Ok(Path::new("/").join(app).join(name))
}

/// Reads a whole file from local storage.
pub fn read_file(path: &Path) -> Result<Vec<u8>, PlatformError> {
    let storage = storage(path)?;
    let entry = storage
        .get_item(&key(path))
        .map_err(|e| js_error(path, e))?
        .ok_or_else(|| PlatformError::io(path, "not found"))?;
    decode(&entry).ok_or_else(|| PlatformError::io(path, "the stored entry is damaged"))
}

/// Replaces the file at `path` with `data` in one `setItem`. Fails when local storage is off or
/// full.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), PlatformError> {
    if path.file_name().is_none() {
        return Err(PlatformError::Unsupported("write_atomic needs a file name"));
    }
    storage(path)?
        .set_item(&key(path), &encode(data))
        .map_err(|e| js_error(path, e))
}

pub(super) fn load_or_quarantine_capped<T, E: std::fmt::Display>(
    path: &Path,
    max_bytes: u64,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<Loaded<T>, PlatformError> {
    let storage = storage(path)?;
    let Some(entry) = storage
        .get_item(&key(path))
        .map_err(|e| js_error(path, e))?
    else {
        return Ok(Loaded::Missing);
    };
    let reason = match decode(&entry) {
        None => "the stored entry is damaged".to_string(),
        Some(bytes) if bytes.len() as u64 > max_bytes => {
            format!("the save is larger than {max_bytes} bytes")
        }
        Some(bytes) => match parse(&bytes) {
            Ok(v) => return Ok(Loaded::Read(v)),
            Err(err) => err.to_string(),
        },
    };
    let mut bad = path.as_os_str().to_os_string();
    bad.push(".bad");
    let bad = PathBuf::from(bad);
    storage
        .set_item(&key(&bad), &entry)
        .map_err(|e| js_error(&bad, e))?;
    storage
        .remove_item(&key(path))
        .map_err(|e| js_error(path, e))?;
    Ok(Loaded::Quarantined {
        reason,
        moved_to: bad,
    })
}

fn storage(path: &Path) -> Result<web_sys::Storage, PlatformError> {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .ok_or_else(|| PlatformError::io(path, "the browser's local storage is off"))
}

fn key(path: &Path) -> String {
    format!("{PREFIX}{}", path.to_string_lossy())
}

fn js_error(path: &Path, err: wasm_bindgen::JsValue) -> PlatformError {
    PlatformError::io(path, format!("local storage: {err:?}"))
}

fn encode(data: &[u8]) -> String {
    match std::str::from_utf8(data) {
        Ok(text) => format!("t{text}"),
        Err(_) => format!("b{}", base64(data)),
    }
}

fn decode(entry: &str) -> Option<Vec<u8>> {
    if let Some(text) = entry.strip_prefix('t') {
        return Some(text.as_bytes().to_vec());
    }
    unbase64(entry.strip_prefix('b')?)
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = ALPHABET.iter().position(|&a| a == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}
