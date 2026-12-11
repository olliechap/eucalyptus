//! The browser build's files in memory (PLAT-27): the copy that keeps reads synchronous, and
//! which IndexedDB transactions and local-storage journal entries each change needs. It calls
//! no browser API, so the rules it keeps are tested natively; `storage_web.rs` carries them out.
//!
//! The rules: a transaction writes each key it names as the copy holds it then (or deletes it),
//! so transactions applied in order leave IndexedDB equal to the copy. A key stays pending until
//! its newest transaction completes. When the page is hidden, every pending key is journaled in
//! local storage, synchronously, and the next start reads the journal over IndexedDB. A journal
//! entry is removed only once a transaction as new as its value has completed, so an older
//! journal never undoes a later save, and a write still in flight never loses the copy before
//! it.

use std::collections::BTreeMap;

/// One IndexedDB readwrite transaction to issue: `keys` are written as the copy holds them now,
/// or deleted when it has none. `complete` or `fail` is called with `seq` when it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Txn {
    pub seq: u64,
    pub keys: Vec<String>,
}

/// A local-storage journal change for `pagehide`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Journal<'a> {
    /// Keep `key`'s bytes in local storage until its transaction completes.
    Set(&'a str, &'a [u8]),
    /// `key` is being deleted: an old journal entry must not bring it back.
    Remove(&'a str),
}

/// The files of a browser build, in memory, with the transactions still in flight.
#[derive(Debug, Default)]
pub(super) struct WebFiles {
    files: BTreeMap<String, Vec<u8>>,
    /// Each key's newest transaction that has not completed.
    pending: BTreeMap<String, u64>,
    /// The keys of each transaction in flight.
    in_flight: BTreeMap<u64, Vec<String>>,
    /// Keys with an entry in local storage (an earlier build's, or a journal), each with the
    /// transaction that writes the same value: once it or a later one completes, IndexedDB holds
    /// that value or a newer one, and the entry goes.
    journaled: BTreeMap<String, u64>,
    next_seq: u64,
}

impl WebFiles {
    /// The copy at start: IndexedDB's entries, with local storage's on top (an earlier build's
    /// files, or the journal of writes that had not completed). Returns the transaction that
    /// moves local storage's entries into IndexedDB, if there are any; each stays in local
    /// storage until that transaction (or a later one of its key) completes.
    pub fn load(
        stored: impl IntoIterator<Item = (String, Vec<u8>)>,
        journal: impl IntoIterator<Item = (String, Vec<u8>)>,
    ) -> (Self, Option<Txn>) {
        let mut files = WebFiles {
            files: stored.into_iter().collect(),
            ..WebFiles::default()
        };
        let mut keys = Vec::new();
        for (key, bytes) in journal {
            files.files.insert(key.clone(), bytes);
            keys.push(key);
        }
        if keys.is_empty() {
            return (files, None);
        }
        let txn = files.txn(keys);
        for key in &txn.keys {
            files.journaled.insert(key.clone(), txn.seq);
        }
        (files, Some(txn))
    }

    pub fn read(&self, key: &str) -> Option<&[u8]> {
        self.files.get(key).map(Vec::as_slice)
    }

    /// Replaces `key` with `data` in the copy.
    pub fn write(&mut self, key: &str, data: &[u8]) -> Txn {
        self.files.insert(key.to_string(), data.to_vec());
        self.txn(vec![key.to_string()])
    }

    /// Moves `key`'s bytes to `bad` (replacing an older one), in one transaction.
    pub fn quarantine(&mut self, key: &str, bad: &str) -> Txn {
        if let Some(bytes) = self.files.remove(key) {
            self.files.insert(bad.to_string(), bytes);
        }
        self.txn(vec![bad.to_string(), key.to_string()])
    }

    /// Transaction `seq` completed. Returns the journal entries to remove from local storage:
    /// those of its keys that IndexedDB now holds at least as new. Transactions on one store
    /// complete in the order they were made, so that is every journal of the same or an older
    /// transaction.
    pub fn complete(&mut self, seq: u64) -> Vec<String> {
        let mut unjournal = Vec::new();
        for key in self.in_flight.remove(&seq).unwrap_or_default() {
            if self.pending.get(&key) == Some(&seq) {
                self.pending.remove(&key);
            }
            if self
                .journaled
                .get(&key)
                .is_some_and(|&journal| journal <= seq)
            {
                self.journaled.remove(&key);
                unjournal.push(key);
            }
        }
        unjournal
    }

    /// Transaction `seq` was aborted (a full quota, a closed database). Its keys stay pending,
    /// so the next `pagehide` journals them and the next start writes them again.
    pub fn fail(&mut self, seq: u64) {
        self.in_flight.remove(&seq);
    }

    /// The page is being hidden: the journal entries to write synchronously, one for each key
    /// whose newest transaction has not completed.
    pub fn page_hide(&mut self) -> Vec<Journal<'_>> {
        let mut out = Vec::with_capacity(self.pending.len());
        for (key, &seq) in &self.pending {
            match self.files.get(key) {
                Some(bytes) => {
                    self.journaled.insert(key.clone(), seq);
                    out.push(Journal::Set(key, bytes));
                }
                None => {
                    self.journaled.remove(key);
                    out.push(Journal::Remove(key));
                }
            }
        }
        out
    }

    /// How many keys have a transaction that has not completed.
    #[cfg(test)]
    pub fn unsaved(&self) -> usize {
        self.pending.len()
    }

    fn txn(&mut self, keys: Vec<String>) -> Txn {
        self.next_seq += 1;
        let seq = self.next_seq;
        for key in &keys {
            self.pending.insert(key.clone(), seq);
        }
        self.in_flight.insert(seq, keys.clone());
        Txn { seq, keys }
    }
}

/// A local-storage entry: the file's text after `t`, or, for bytes that are not UTF-8, base64
/// after `b`.
pub(super) fn encode(data: &[u8]) -> String {
    match std::str::from_utf8(data) {
        Ok(text) => format!("t{text}"),
        Err(_) => format!("b{}", base64(data)),
    }
}

pub(super) fn decode(entry: &str) -> Option<Vec<u8>> {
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

/// The names of local storage's engine entries (`(name, entry)`, the prefix already taken off)
/// that do not decode, so the start can name them once (PLAT-34). They are left in place.
pub(super) fn undecodable(entries: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
    entries
        .into_iter()
        .filter(|(_, entry)| decode(entry).is_none())
        .map(|(name, _)| name)
        .collect()
}

/// How long the start waits for IndexedDB to open and load before it goes on with local storage
/// (PLAT-34): a timer, not a loop. A late `success` closes the database and changes nothing.
pub(super) const OPEN_TIMEOUT_MS: i32 = 10_000;

/// The open's outcome is decided once: by the first of `success`, `error`, `blocked` and the
/// timer. A later one finds it decided and, for a database it holds, closes it.
#[derive(Debug, Default)]
pub(super) struct OpenRace {
    decided: bool,
}

impl OpenRace {
    /// True for the first outcome, which the start acts on; false for every later one.
    pub fn decide(&mut self) -> bool {
        !std::mem::replace(&mut self.decided, true)
    }

    pub fn decided(&self) -> bool {
        self.decided
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IndexedDB and local storage as two maps, so a test can apply what the page would.
    #[derive(Default)]
    struct Page {
        idb: BTreeMap<String, Vec<u8>>,
        local: BTreeMap<String, Vec<u8>>,
    }

    /// A transaction as the page issues it: each key's value in the copy at that moment.
    struct Issued {
        seq: u64,
        values: Vec<(String, Option<Vec<u8>>)>,
    }

    fn issue(files: &WebFiles, txn: Txn) -> Issued {
        Issued {
            seq: txn.seq,
            values: txn
                .keys
                .into_iter()
                .map(|key| {
                    let value = files.read(&key).map(<[u8]>::to_vec);
                    (key, value)
                })
                .collect(),
        }
    }

    impl Page {
        /// The transaction commits: IndexedDB takes the values it was issued with.
        fn commit(&mut self, files: &mut WebFiles, txn: &Issued) {
            for (key, value) in &txn.values {
                match value {
                    Some(bytes) => self.idb.insert(key.clone(), bytes.clone()),
                    None => self.idb.remove(key),
                };
            }
            for key in files.complete(txn.seq) {
                self.local.remove(&key);
            }
        }

        fn hide(&mut self, files: &mut WebFiles) {
            for entry in files.page_hide() {
                match entry {
                    Journal::Set(key, bytes) => {
                        self.local.insert(key.to_string(), bytes.to_vec());
                    }
                    Journal::Remove(key) => {
                        self.local.remove(key);
                    }
                }
            }
        }

        fn reload(&self) -> (WebFiles, Option<Txn>) {
            WebFiles::load(self.idb.clone(), self.local.clone())
        }
    }

    const SAVE: &str = "/game/saves/slot1.sav";

    #[test]
    fn a_reload_straight_after_a_save_keeps_it() {
        let mut page = Page::default();
        let (mut files, _) = page.reload();
        let txn = files.write(SAVE, b"\xffslot");
        assert_eq!(files.read(SAVE), Some(&b"\xffslot"[..]));
        // The player reloads at once: the page is hidden and goes before the transaction
        // completes.
        page.hide(&mut files);
        drop((txn, files));
        assert!(page.idb.is_empty());
        let (mut reloaded, moved) = page.reload();
        assert_eq!(reloaded.read(SAVE), Some(&b"\xffslot"[..]));
        let moved = moved.expect("the journal moves into IndexedDB");
        assert_eq!(moved.keys, vec![SAVE.to_string()]);
        // Once the move completes, the journal is gone and IndexedDB alone holds the save.
        let moved = issue(&reloaded, moved);
        page.commit(&mut reloaded, &moved);
        assert!(page.local.is_empty());
        assert_eq!(page.reload().0.read(SAVE), Some(&b"\xffslot"[..]));
    }

    #[test]
    fn a_completed_save_needs_no_journal() {
        let mut page = Page::default();
        let (mut files, moved) = page.reload();
        assert!(moved.is_none());
        let txn = files.write(SAVE, b"done");
        let txn = issue(&files, txn);
        assert_eq!(files.unsaved(), 1);
        page.commit(&mut files, &txn);
        assert_eq!(files.unsaved(), 0);
        page.hide(&mut files);
        assert!(page.local.is_empty());
        let (reloaded, moved) = page.reload();
        assert!(moved.is_none());
        assert_eq!(reloaded.read(SAVE), Some(&b"done"[..]));
    }

    #[test]
    fn an_older_journal_never_undoes_a_later_save() {
        let mut page = Page::default();
        let (mut files, _) = page.reload();
        let v1 = files.write(SAVE, b"v1");
        let v1 = issue(&files, v1);
        page.commit(&mut files, &v1);
        let v2 = files.write(SAVE, b"v2");
        let v2 = issue(&files, v2);
        // Hidden (into the back-forward cache) while v2 is in flight, then shown again.
        page.hide(&mut files);
        assert_eq!(page.local.get(SAVE), Some(&b"v2".to_vec()));
        let v3 = files.write(SAVE, b"v3");
        let v3 = issue(&files, v3);
        // v3 is in flight. A reload now reads v2 (journal or IndexedDB), never v1.
        assert_eq!(page.reload().0.read(SAVE), Some(&b"v2"[..]));
        page.commit(&mut files, &v2);
        // IndexedDB holds v2, as new as the journal, so the journal goes.
        assert!(page.local.is_empty());
        assert_eq!(page.reload().0.read(SAVE), Some(&b"v2"[..]));
        // Hidden again with v3 in flight: the journal holds v3, and v3's completion clears it.
        page.hide(&mut files);
        assert_eq!(page.local.get(SAVE), Some(&b"v3".to_vec()));
        page.commit(&mut files, &v3);
        assert!(page.local.is_empty());
        assert_eq!(page.reload().0.read(SAVE), Some(&b"v3"[..]));

        // Journal v4, and v4 is aborted: the journal is all that holds it, so it stays while v5
        // is in flight, and goes once v5, newer, completes.
        let v4 = files.write(SAVE, b"v4");
        let v4 = issue(&files, v4);
        page.hide(&mut files);
        files.fail(v4.seq);
        let v5 = files.write(SAVE, b"v5");
        let v5 = issue(&files, v5);
        assert_eq!(page.reload().0.read(SAVE), Some(&b"v4"[..]));
        page.commit(&mut files, &v5);
        assert!(page.local.is_empty());
        assert_eq!(page.reload().0.read(SAVE), Some(&b"v5"[..]));
    }

    #[test]
    fn an_earlier_builds_local_storage_moves_in() {
        let mut page = Page::default();
        page.idb.insert(SAVE.into(), b"stale".to_vec());
        page.idb.insert("/game/config/a".into(), b"kept".to_vec());
        page.local.insert(SAVE.into(), b"newer".to_vec());
        page.local
            .insert("/game/config/b".into(), b"settings".to_vec());
        let (mut files, moved) = page.reload();
        assert_eq!(files.read(SAVE), Some(&b"newer"[..]));
        assert_eq!(files.read("/game/config/a"), Some(&b"kept"[..]));
        assert_eq!(files.read("/game/config/b"), Some(&b"settings"[..]));
        let moved = moved.unwrap();
        assert_eq!(moved.keys.len(), 2);
        let moved = issue(&files, moved);
        assert_eq!(files.unsaved(), 2);
        // Until the move completes, local storage keeps them.
        page.hide(&mut files);
        assert_eq!(page.local.len(), 2);
        page.commit(&mut files, &moved);
        assert!(page.local.is_empty());
        assert_eq!(page.idb.get(SAVE), Some(&b"newer".to_vec()));
        assert_eq!(page.idb.len(), 3);
    }

    #[test]
    fn a_failed_write_stays_pending_for_the_journal() {
        let mut page = Page::default();
        let (mut files, _) = page.reload();
        let txn = files.write(SAVE, b"over quota");
        files.fail(txn.seq);
        assert_eq!(files.unsaved(), 1);
        page.hide(&mut files);
        assert_eq!(page.local.get(SAVE), Some(&b"over quota".to_vec()));
        let (mut reloaded, moved) = page.reload();
        assert_eq!(reloaded.read(SAVE), Some(&b"over quota"[..]));
        let moved = issue(&reloaded, moved.unwrap());
        page.commit(&mut reloaded, &moved);
        assert!(page.local.is_empty());
    }

    #[test]
    fn quarantine_moves_the_entry_in_one_transaction() {
        let mut page = Page::default();
        let bad = format!("{SAVE}.bad");
        page.local.insert(SAVE.into(), b"torn".to_vec());
        let (mut files, moved) = page.reload();
        let moved = issue(&files, moved.unwrap());
        let txn = files.quarantine(SAVE, &bad);
        assert_eq!(txn.keys, vec![bad.clone(), SAVE.to_string()]);
        let txn = issue(&files, txn);
        assert_eq!(files.read(SAVE), None);
        assert_eq!(files.read(&bad), Some(&b"torn"[..]));
        // Hidden before either transaction completes: the old journal must not bring the
        // broken save back, and the `.bad` copy is kept.
        page.hide(&mut files);
        assert_eq!(page.local.get(SAVE), None);
        assert_eq!(page.local.get(&bad), Some(&b"torn".to_vec()));
        page.commit(&mut files, &moved);
        page.commit(&mut files, &txn);
        assert!(page.local.is_empty());
        assert_eq!(page.idb.get(SAVE), None);
        assert_eq!(page.idb.get(&bad), Some(&b"torn".to_vec()));
    }
    /// PLAT-34: local-storage entries that do not decode are named, not dropped or read.
    #[test]
    fn undecodable_entries_are_named() {
        let bin = [0xff_u8, 0, 7, 200];
        for bytes in [&b"settings"[..], &bin[..], &[][..]] {
            assert_eq!(decode(&encode(bytes)).unwrap(), bytes);
        }
        let bad = undecodable([
            ("/g/config/settings.ron".to_string(), encode(b"x = 1")),
            ("/g/saves/a".to_string(), "b!!not base64".to_string()),
            ("/g/saves/b".to_string(), "zsomething".to_string()),
            ("/g/saves/c".to_string(), encode(&bin)),
        ]);
        assert_eq!(bad, ["/g/saves/a", "/g/saves/b"]);
    }

    /// PLAT-34: the open is decided once, by the first of success, error, blocked and the timer.
    #[test]
    fn the_open_is_decided_once() {
        let mut race = OpenRace::default();
        assert!(!race.decided());
        assert!(race.decide(), "the timer, say");
        assert!(race.decided());
        assert!(!race.decide(), "a late success changes nothing");
        const { assert!(OPEN_TIMEOUT_MS > 0) };
    }

    /// PLAT-34: after the database closes, each write fails at once and stays pending, so the
    /// journal carries every one of them to local storage and the next start moves them in.
    #[test]
    fn writes_after_the_database_closes_all_reach_the_journal() {
        let (mut files, _) = WebFiles::load([("/s/old".to_string(), b"1".to_vec())], []);
        let a = files.write("/s/a", b"a");
        files.fail(a.seq);
        let journal: Vec<_> = files
            .page_hide()
            .into_iter()
            .map(|j| format!("{j:?}"))
            .collect();
        assert_eq!(journal.len(), 1);
        let b = files.write("/s/b", b"b");
        files.fail(b.seq);
        let journal = files.page_hide();
        assert_eq!(
            journal,
            [Journal::Set("/s/a", b"a"), Journal::Set("/s/b", b"b")]
        );
        let (reloaded, moved) = WebFiles::load(
            [("/s/old".to_string(), b"1".to_vec())],
            [
                ("/s/a".to_string(), b"a".to_vec()),
                ("/s/b".to_string(), b"b".to_vec()),
            ],
        );
        assert_eq!(moved.unwrap().keys, ["/s/a", "/s/b"]);
        assert_eq!(reloaded.read("/s/b"), Some(&b"b"[..]));
    }
}
