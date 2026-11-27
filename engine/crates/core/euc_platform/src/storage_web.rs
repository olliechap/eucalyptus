//! Storage for a browser build (wasm32). Once [`open_web_storage`] has run, the files live in
//! the page's IndexedDB (database `euc`, object store `files`, keyed by path, values as bytes)
//! behind a copy in memory, so reads stay synchronous and each write goes through to IndexedDB
//! in a transaction of its own (`storage_web_files.rs` keeps the rules). Before that, or when
//! IndexedDB cannot open, every file is one entry in local storage keyed by its path, as PLAT-24
//! kept them: local storage is synchronous and one `setItem` replaces an entry whole, but it
//! holds a few MiB a site.
//!
//! A local-storage entry is the file's text after `t`, or, for bytes that are not UTF-8, base64
//! after `b`. The journal of writes still in flight when the page is hidden uses the same
//! entries, so an earlier build's files and the journal move into IndexedDB by one path.
//!
//! Nothing here waits: IndexedDB's requests and transactions finish in browser events, and the
//! callbacks below run there, on the page's one thread.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::js_sys::{Array, Function, Object, Reflect, Uint8Array};
use web_sys::{Event, IdbDatabase, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransaction};

use super::web_files::{Journal, Txn, WebFiles};
use super::{KnownDir, Loaded};
use crate::PlatformError;

/// Every local-storage key starts with this, so the engine's entries stand apart from the
/// page's own.
const PREFIX: &str = "euc:";
const DATABASE: &str = "euc";
const STORE: &str = "files";
/// The property a transaction carries its sequence number in, for the shared callbacks.
const SEQ: &str = "eucSeq";

/// Where a browser build keeps its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebStorage {
    /// In IndexedDB, loaded into memory.
    IndexedDb,
    /// IndexedDB could not be opened (a browser setting, a private window, a failed upgrade):
    /// the files stay in local storage, as PLAT-24 kept them.
    LocalStorage { reason: String },
}

enum State {
    /// Local storage: before [`open_web_storage`], while it opens, or after it failed.
    Local,
    Indexed(Indexed),
}

struct Indexed {
    db: IdbDatabase,
    files: WebFiles,
    /// One `complete` and one `abort` callback serve every transaction.
    on_complete: Closure<dyn FnMut(Event)>,
    on_abort: Closure<dyn FnMut(Event)>,
    _on_page_hide: Closure<dyn FnMut(Event)>,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::Local) };
}

/// Runs `f` on the IndexedDB backend, or returns `None` when the files are in local storage.
fn with_indexed<R>(f: impl FnOnce(&mut Indexed) -> R) -> Option<R> {
    STATE.with(|state| match &mut *state.borrow_mut() {
        State::Indexed(indexed) => Some(f(indexed)),
        State::Local => None,
    })
}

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

/// Reads a whole file, from the copy in memory or from local storage.
pub fn read_file(path: &Path) -> Result<Vec<u8>, PlatformError> {
    let name = store_name(path);
    if let Some(found) = with_indexed(|ix| ix.files.read(&name).map(<[u8]>::to_vec)) {
        return found.ok_or_else(|| PlatformError::io(path, "not found"));
    }
    let entry = local(path)?
        .get_item(&key(&name))
        .map_err(|e| js_error(path, e))?
        .ok_or_else(|| PlatformError::io(path, "not found"))?;
    decode(&entry).ok_or_else(|| PlatformError::io(path, "the stored entry is damaged"))
}

/// Replaces the file at `path` with `data`. With IndexedDB the copy in memory takes it at once
/// and a transaction writes it through (what that promises is in `storage.rs`); in local
/// storage it is one `setItem`, which fails when local storage is off or full.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), PlatformError> {
    if path.file_name().is_none() {
        return Err(PlatformError::Unsupported("write_atomic needs a file name"));
    }
    let name = store_name(path);
    if with_indexed(|ix| {
        let txn = ix.files.write(&name, data);
        ix.issue(txn);
    })
    .is_some()
    {
        return Ok(());
    }
    local(path)?
        .set_item(&key(&name), &encode(data))
        .map_err(|e| js_error(path, e))
}

pub(super) fn load_or_quarantine_capped<T, E: std::fmt::Display>(
    path: &Path,
    max_bytes: u64,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<Loaded<T>, PlatformError> {
    let name = store_name(path);
    let mut bad = path.as_os_str().to_os_string();
    bad.push(".bad");
    let bad = PathBuf::from(bad);
    // The bytes are copied out first, so `parse` runs with no borrow of the backend held.
    let stored = with_indexed(|ix| {
        ix.files.read(&name).map(|bytes| {
            (bytes.len() as u64 <= max_bytes)
                .then(|| bytes.to_vec())
                .ok_or(bytes.len())
        })
    });
    let Some(stored) = stored else {
        return local_load_or_quarantine(path, &name, &bad, max_bytes, parse);
    };
    let reason = match stored {
        None => return Ok(Loaded::Missing),
        Some(Err(_)) => format!("the save is larger than {max_bytes} bytes"),
        Some(Ok(bytes)) => match parse(&bytes) {
            Ok(v) => return Ok(Loaded::Read(v)),
            Err(err) => err.to_string(),
        },
    };
    let bad_name = store_name(&bad);
    with_indexed(|ix| {
        let txn = ix.files.quarantine(&name, &bad_name);
        ix.issue(txn);
    });
    Ok(Loaded::Quarantined {
        reason,
        moved_to: bad,
    })
}

fn local_load_or_quarantine<T, E: std::fmt::Display>(
    path: &Path,
    name: &str,
    bad: &Path,
    max_bytes: u64,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<Loaded<T>, PlatformError> {
    let storage = local(path)?;
    let Some(entry) = storage
        .get_item(&key(name))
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
    storage
        .set_item(&key(&store_name(bad)), &entry)
        .map_err(|e| js_error(bad, e))?;
    storage
        .remove_item(&key(name))
        .map_err(|e| js_error(path, e))?;
    Ok(Loaded::Quarantined {
        reason,
        moved_to: bad.to_path_buf(),
    })
}

/// Opens the page's IndexedDB, loads every file into memory, moves local storage's entries (an
/// earlier build's files, or the journal of writes a hidden page had in flight) into it, and
/// then calls `done`. The client calls it before a game starts; until `done`, the storage calls
/// use local storage.
///
/// It never blocks: `done` runs from a later browser event, or at once when the page has no
/// IndexedDB. Where IndexedDB cannot open, `done` gets [`WebStorage::LocalStorage`] with the
/// reason, and the files stay in local storage.
pub fn open_web_storage(done: impl FnOnce(WebStorage) + 'static) {
    if with_indexed(|_| ()).is_some() {
        done(WebStorage::IndexedDb);
        return;
    }
    let done = Rc::new(RefCell::new(Some(done)));
    let finish = move |storage: WebStorage| {
        if let Some(done) = done.borrow_mut().take() {
            done(storage);
        }
    };
    let request = match web_sys::window()
        .ok_or_else(|| "the page has no window".to_string())
        .and_then(|window| {
            window
                .indexed_db()
                .map_err(describe)?
                .ok_or_else(|| "the browser has no IndexedDB".to_string())
        })
        .and_then(|factory| factory.open_with_u32(DATABASE, 1).map_err(describe))
    {
        Ok(request) => request,
        Err(reason) => return finish(WebStorage::LocalStorage { reason }),
    };
    let fail = {
        let finish = finish.clone();
        move |reason: String| finish(WebStorage::LocalStorage { reason })
    };

    let upgrade = Closure::once_into_js(|event: Event| {
        if let Some(db) = request_db(&event)
            && !db.object_store_names().contains(STORE)
        {
            let _ = db.create_object_store(STORE);
        }
    });
    request.set_onupgradeneeded(Some(upgrade.unchecked_ref()));

    let on_error = {
        let fail = fail.clone();
        Closure::once_into_js(move |event: Event| {
            let reason = event
                .target()
                .and_then(|t| t.dyn_into::<IdbRequest>().ok())
                .and_then(|r| r.error().ok().flatten())
                .map_or_else(|| "IndexedDB did not open".to_string(), |e| e.message());
            fail(reason);
        })
    };
    request.set_onerror(Some(on_error.unchecked_ref()));

    let on_success = Closure::once_into_js(move |event: Event| {
        let Some(db) = request_db(&event) else {
            return fail("IndexedDB opened no database".into());
        };
        if let Err(reason) = read_all(db, finish, fail.clone()) {
            fail(reason);
        }
    });
    request.set_onsuccess(Some(on_success.unchecked_ref()));
}

/// Reads every file in one readonly transaction, then starts the IndexedDB backend.
fn read_all(
    db: IdbDatabase,
    finish: impl FnOnce(WebStorage) + 'static,
    fail: impl FnOnce(String) + 'static,
) -> Result<(), String> {
    let tx = db.transaction_with_str(STORE).map_err(describe)?;
    let store = tx.object_store(STORE).map_err(describe)?;
    let keys = store.get_all_keys().map_err(describe)?;
    let values = store.get_all().map_err(describe)?;
    let fail = Rc::new(RefCell::new(Some(fail)));
    let on_complete = {
        let fail = fail.clone();
        Closure::once_into_js(move |_: Event| match (keys.result(), values.result()) {
            (Ok(keys), Ok(values)) => {
                start(db, &keys.unchecked_into(), &values.unchecked_into());
                fail.borrow_mut().take();
                finish(WebStorage::IndexedDb);
            }
            (Err(e), _) | (_, Err(e)) => {
                if let Some(fail) = fail.borrow_mut().take() {
                    fail(describe(e));
                }
            }
        })
    };
    tx.set_oncomplete(Some(on_complete.unchecked_ref()));
    let on_abort = Closure::once_into_js(move |_: Event| {
        if let Some(fail) = fail.borrow_mut().take() {
            fail("reading IndexedDB failed".into());
        }
    });
    tx.set_onabort(Some(on_abort.unchecked_ref()));
    Ok(())
}

/// Builds the copy in memory from IndexedDB's entries with local storage's on top, switches the
/// storage calls to it, moves local storage's entries in, and journals on `pagehide`.
fn start(db: IdbDatabase, keys: &Array, values: &Array) {
    let stored: Vec<(String, Vec<u8>)> = keys
        .iter()
        .zip(values.iter())
        .filter_map(|(key, value)| {
            let bytes = value.dyn_into::<Uint8Array>().ok()?.to_vec();
            Some((key.as_string()?, bytes))
        })
        .collect();
    let journal = local_entries();
    let (files, moved) = WebFiles::load(stored, journal);
    let on_complete = Closure::<dyn FnMut(Event)>::new(|event: Event| {
        let Some(seq) = event_seq(&event) else {
            return;
        };
        let unjournal = with_indexed(|ix| ix.files.complete(seq)).unwrap_or_default();
        if let Ok(storage) = local(Path::new(STORE)) {
            for name in unjournal {
                let _ = storage.remove_item(&key(&name));
            }
        }
    });
    let on_abort = Closure::<dyn FnMut(Event)>::new(|event: Event| {
        let Some(seq) = event_seq(&event) else {
            return;
        };
        let reason = event
            .target()
            .and_then(|t| t.dyn_into::<IdbTransaction>().ok())
            .and_then(|tx| tx.error())
            .map_or_else(|| "aborted".to_string(), |e| e.message());
        warn(&format!(
            "a save did not reach IndexedDB ({reason}); it is kept in local storage"
        ));
        with_indexed(|ix| {
            ix.files.fail(seq);
            ix.journal();
        });
    });
    let on_page_hide = Closure::<dyn FnMut(Event)>::new(|_: Event| {
        with_indexed(Indexed::journal);
    });
    if let Some(window) = web_sys::window() {
        let _ = window
            .add_event_listener_with_callback("pagehide", on_page_hide.as_ref().unchecked_ref());
    }
    STATE.with(|state| {
        *state.borrow_mut() = State::Indexed(Indexed {
            db,
            files,
            on_complete,
            on_abort,
            _on_page_hide: on_page_hide,
        });
    });
    if let Some(txn) = moved {
        with_indexed(|ix| ix.issue(txn));
    }
}

impl Indexed {
    /// Starts `txn`: a durable readwrite transaction that writes each of its keys as the copy
    /// holds them now, or deletes them. When it cannot start, its keys are journaled at once.
    fn issue(&mut self, txn: Txn) {
        if let Err(err) = self.try_issue(&txn) {
            warn(&format!(
                "a save could not go to IndexedDB ({}); it is kept in local storage",
                describe(err)
            ));
            self.files.fail(txn.seq);
            self.journal();
        }
    }

    fn try_issue(&self, txn: &Txn) -> Result<(), JsValue> {
        let tx = self.readwrite()?;
        let fill = || -> Result<(), JsValue> {
            Reflect::set(&tx, &SEQ.into(), &(txn.seq as f64).into())?;
            tx.set_oncomplete(Some(self.on_complete.as_ref().unchecked_ref()));
            tx.set_onabort(Some(self.on_abort.as_ref().unchecked_ref()));
            let store: IdbObjectStore = tx.object_store(STORE)?;
            for name in &txn.keys {
                let id = JsValue::from_str(name);
                match self.files.read(name) {
                    Some(bytes) => store.put_with_key(&Uint8Array::from(bytes), &id)?,
                    None => store.delete(&id)?,
                };
            }
            Ok(())
        };
        if let Err(err) = fill() {
            // Nothing of a half-made transaction may land; its abort event finds no keys.
            let _ = tx.abort();
            return Err(err);
        }
        // Commit now rather than when the task ends; a browser without `commit` commits then.
        // web-sys marks it deprecated, but IndexedDB 3.0 has it (Chrome 76, Firefox 74,
        // Safari 15).
        #[allow(deprecated)]
        let _ = tx.commit();
        Ok(())
    }

    /// `db.transaction("files", "readwrite", { durability: "strict" })`: complete then means on
    /// disk. web-sys marks transaction options unstable, so the call goes through `Reflect`; a
    /// browser that does not know them ignores the argument.
    fn readwrite(&self) -> Result<IdbTransaction, JsValue> {
        let options = Object::new();
        Reflect::set(&options, &"durability".into(), &"strict".into())?;
        let transaction: Function = Reflect::get(&self.db, &"transaction".into())?.dyn_into()?;
        transaction
            .call3(&self.db, &STORE.into(), &"readwrite".into(), &options)?
            .dyn_into()
    }

    /// Writes the journal for every file still in flight into local storage, synchronously.
    fn journal(&mut self) {
        let Ok(storage) = local(Path::new(STORE)) else {
            return;
        };
        for entry in self.files.page_hide() {
            match entry {
                Journal::Set(name, bytes) => {
                    if storage.set_item(&key(name), &encode(bytes)).is_err() {
                        warn(&format!(
                            "{name}: local storage is full; the save may not survive a reload"
                        ));
                    }
                }
                Journal::Remove(name) => {
                    let _ = storage.remove_item(&key(name));
                }
            }
        }
    }
}

/// Local storage's engine entries, by name, that decode.
fn local_entries() -> Vec<(String, Vec<u8>)> {
    let Ok(storage) = local(Path::new(STORE)) else {
        return Vec::new();
    };
    let count = storage.length().unwrap_or(0);
    (0..count)
        .filter_map(|i| storage.key(i).ok().flatten())
        .filter_map(|k| {
            let name = k.strip_prefix(PREFIX)?.to_string();
            let bytes = decode(&storage.get_item(&k).ok()??)?;
            Some((name, bytes))
        })
        .collect()
}

fn request_db(event: &Event) -> Option<IdbDatabase> {
    event
        .target()?
        .dyn_into::<IdbOpenDbRequest>()
        .ok()?
        .result()
        .ok()?
        .dyn_into()
        .ok()
}

fn event_seq(event: &Event) -> Option<u64> {
    let tx = event.target()?;
    Reflect::get(&tx, &SEQ.into())
        .ok()?
        .as_f64()
        .map(|seq| seq as u64)
}

fn local(path: &Path) -> Result<web_sys::Storage, PlatformError> {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .ok_or_else(|| PlatformError::io(path, "the browser's local storage is off"))
}

/// A file's name in the store: its path.
fn store_name(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A file's local-storage key.
fn key(name: &str) -> String {
    format!("{PREFIX}{name}")
}

fn js_error(path: &Path, err: JsValue) -> PlatformError {
    PlatformError::io(path, format!("local storage: {err:?}"))
}

fn describe(err: JsValue) -> String {
    err.dyn_ref::<web_sys::js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| err.as_string())
        .unwrap_or_else(|| format!("{err:?}"))
}

fn warn(message: &str) {
    web_sys::console::warn_1(&message.into());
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
