//! `.mloc` version 1 (UI-34): one locale's strings as a game ships them, little-endian and
//! without padding:
//!
//! | Part | Bytes |
//! |---|---|
//! | magic `MLOC` | 4 |
//! | version `u16` = 1, flags `u16` (bit 0: ids present; the others are 0) | 4 |
//! | `count`, `tag_len`, `text_len`, `ids_len`, each `u32` | 16 |
//! | the normalised BCP-47 tag | `tag_len` |
//! | index: `count` of (`key: u64`, `offset: u32`, `len: u32`), keys strictly ascending | 16 × `count` |
//! | the messages' MessageFormat 2 source, UTF-8, in index order with no gap | `text_len` |
//! | with bit 0: `count` of (`offset: u32`, `len: u32`), then the ids, UTF-8, likewise | 8 × `count` + `ids_len` |
//!
//! The lengths add up to the file exactly, so a table has one encoding. The file is not
//! compressed: the package compresses every block. Messages are source text and are parsed when
//! the table is read, so formatting never parses and the format does not hold the parser's
//! internals.
//!
//! The reader takes bytes it does not trust: every slice is bounds-checked, nothing is allocated
//! from a count or a length before the file is seen to hold that much, and a bad file is
//! [`UiError::CookedTable`].

use euc_reflect::LocKey;

use super::{normalise_locale, Message, StringEntry, StringTable};
use crate::UiError;

const MAGIC: [u8; 4] = *b"MLOC";
const VERSION: u16 = 1;
/// Flag bit 0: the string ids follow the messages.
const FLAG_IDS: u16 = 1;
const HEADER: usize = 24;
const ROW: usize = 16;
const ID_ROW: usize = 8;

/// The largest file, in bytes.
const MAX_FILE: usize = 64 << 20;
/// The most strings in a table.
const MAX_STRINGS: usize = 1_000_000;
/// The longest message, in bytes of source.
const MAX_MESSAGE: usize = 64 << 10;
/// The longest locale tag. Real tags are under 40 bytes.
const MAX_TAG: usize = 255;

fn bad(what: impl Into<String>) -> UiError {
    UiError::CookedTable(what.into())
}

/// Takes a file apart from the front.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize, what: &str) -> Result<&'a [u8], UiError> {
        let (head, rest) = self
            .rest
            .split_at_checked(len)
            .ok_or_else(|| bad(format!("the file ends inside its {what}")))?;
        self.rest = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self, what: &str) -> Result<[u8; N], UiError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N, what)?);
        Ok(out)
    }

    fn u16(&mut self, what: &str) -> Result<u16, UiError> {
        self.array(what).map(u16::from_le_bytes)
    }

    fn u32(&mut self, what: &str) -> Result<u32, UiError> {
        self.array(what).map(u32::from_le_bytes)
    }

    fn u64(&mut self, what: &str) -> Result<u64, UiError> {
        self.array(what).map(u64::from_le_bytes)
    }

    fn text(&mut self, len: usize, what: &str) -> Result<&'a str, UiError> {
        std::str::from_utf8(self.take(len, what)?).map_err(|_| bad(format!("{what} not UTF-8")))
    }
}

/// Hands out the pieces of a text block, which lie one after the other with no gap.
struct Pieces<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Pieces<'a> {
    /// The next piece, which the file says starts at `offset` and is `len` bytes long.
    fn next(&mut self, offset: u32, len: u32) -> Result<&'a str, &'static str> {
        if offset as usize != self.at {
            return Err("its offset does not follow the one before");
        }
        let end = self
            .at
            .checked_add(len as usize)
            .ok_or("its length is out of range")?;
        let piece = self
            .text
            .get(self.at..end)
            .ok_or("its end is out of range or inside a character")?;
        self.at = end;
        Ok(piece)
    }

    fn finished(&self) -> bool {
        self.at == self.text.len()
    }
}

impl StringTable {
    /// The table as a `.mloc` file, the same bytes whatever order its strings were added in.
    /// Comments, contexts and `max_chars` are left out. So are the ids, unless `ids`: they name
    /// content a player has not seen yet, and without them a missing key draws as its hash. An
    /// error when the locale is not a valid tag, a message did not parse, an asked-for id is not
    /// known, or the table is over the format's limits (64 MiB, 1,000,000 strings, 64 KiB a
    /// message).
    pub fn to_mloc(&self, ids: bool) -> Result<Vec<u8>, UiError> {
        let tag = normalise_locale(&self.locale)
            .filter(|t| t.len() <= MAX_TAG)
            .ok_or_else(|| bad(format!("{} is not a locale tag", self.locale)))?;
        if let Some((id, error)) = self.invalid().next() {
            return Err(UiError::Loc {
                id: id.to_string(),
                error: error.clone(),
            });
        }
        if self.entries.len() > MAX_STRINGS {
            return Err(bad(format!("{} strings, over {MAX_STRINGS}", self.len())));
        }
        let mut index = Vec::with_capacity(self.entries.len() * ROW);
        let mut texts = String::new();
        let mut id_index = Vec::new();
        let mut id_texts = String::new();
        for (key, (entry, _)) in &self.entries {
            let id = self.id_of(*key);
            let name = || id.map_or_else(|| format!("{:016x}", key.0), str::to_string);
            let text = entry.text.as_str();
            if text.len() > MAX_MESSAGE {
                return Err(bad(format!(
                    "{} is {} bytes, over {MAX_MESSAGE}",
                    name(),
                    text.len()
                )));
            }
            index.extend(key.0.to_le_bytes());
            push_span(&mut index, &mut texts, text)?;
            if ids {
                let id = id.ok_or_else(|| bad(format!("the id of {} is not known", name())))?;
                push_span(&mut id_index, &mut id_texts, id)?;
            }
        }
        let total =
            HEADER + tag.len() + index.len() + texts.len() + id_index.len() + id_texts.len();
        if total > MAX_FILE {
            return Err(bad(format!("{total} bytes, over {MAX_FILE}")));
        }
        let mut out = Vec::with_capacity(total);
        out.extend(MAGIC);
        out.extend(VERSION.to_le_bytes());
        out.extend(if ids { FLAG_IDS } else { 0 }.to_le_bytes());
        for len in [self.entries.len(), tag.len(), texts.len(), id_texts.len()] {
            // Every one is at most `total`, which is under 64 MiB.
            out.extend((len as u32).to_le_bytes());
        }
        out.extend(tag.as_bytes());
        out.extend(index);
        out.extend(texts.as_bytes());
        out.extend(id_index);
        out.extend(id_texts.as_bytes());
        Ok(out)
    }

    /// Reads a `.mloc` file, parsing each message. A file that is not exactly what
    /// [`StringTable::to_mloc`] writes is an error naming what was wrong, never a panic. Without
    /// ids in the file, [`StringTable::ids`] is empty.
    pub fn from_mloc(bytes: &[u8]) -> Result<StringTable, UiError> {
        if bytes.len() > MAX_FILE {
            return Err(bad(format!("{} bytes, over {MAX_FILE}", bytes.len())));
        }
        let mut file = Cursor { rest: bytes };
        if file.array("magic")? != MAGIC {
            return Err(bad("not a .mloc file"));
        }
        let version = file.u16("version")?;
        if version != VERSION {
            return Err(bad(format!(
                "version {version}; this build reads version {VERSION}"
            )));
        }
        let flags = file.u16("flags")?;
        if flags & !FLAG_IDS != 0 {
            return Err(bad(format!("unknown flags {flags:#06x}")));
        }
        let with_ids = flags & FLAG_IDS != 0;
        let [count, tag_len, text_len, ids_len] = [
            file.u32("string count")? as usize,
            file.u32("tag length")? as usize,
            file.u32("text length")? as usize,
            file.u32("id length")? as usize,
        ];
        if count > MAX_STRINGS {
            return Err(bad(format!("{count} strings, over {MAX_STRINGS}")));
        }
        if tag_len > MAX_TAG {
            return Err(bad(format!("a tag of {tag_len} bytes, over {MAX_TAG}")));
        }
        if !with_ids && ids_len != 0 {
            return Err(bad("an id length without ids"));
        }
        let tag = file.text(tag_len, "locale tag")?;
        if normalise_locale(tag).as_deref() != Some(tag) {
            return Err(bad(format!("{tag:?} is not a normalised locale tag")));
        }
        // `count` is at most a million, so neither product overflows.
        let mut index = Cursor {
            rest: file.take(count * ROW, "index")?,
        };
        let mut texts = Pieces {
            text: file.text(text_len, "messages")?,
            at: 0,
        };
        let id_rows = if with_ids { count * ID_ROW } else { 0 };
        let mut id_index = Cursor {
            rest: file.take(id_rows, "id index")?,
        };
        let mut ids = Pieces {
            text: file.text(ids_len, "ids")?,
            at: 0,
        };
        if !file.rest.is_empty() {
            return Err(bad(format!("{} bytes after the end", file.rest.len())));
        }

        let mut table = StringTable::new(tag);
        let mut last = None;
        for _ in 0..count {
            let key = index.u64("index")?;
            if last.is_some_and(|last| last >= key) {
                return Err(bad(format!("key {key:016x} is not in ascending order")));
            }
            last = Some(key);
            let (offset, len) = (index.u32("index")?, index.u32("index")?);
            if len as usize > MAX_MESSAGE {
                return Err(bad(format!(
                    "message {key:016x} is {len} bytes, over {MAX_MESSAGE}"
                )));
            }
            let text = texts
                .next(offset, len)
                .map_err(|why| bad(format!("message {key:016x}: {why}")))?;
            let message = Message::parse(text)
                .map_err(|error| bad(format!("message {key:016x}: {error}")))?;
            let key = LocKey(key);
            if with_ids {
                let (offset, len) = (id_index.u32("id index")?, id_index.u32("id index")?);
                let id = ids
                    .next(offset, len)
                    .map_err(|why| bad(format!("id of {:016x}: {why}", key.0)))?;
                if LocKey::from_id(id) != key {
                    return Err(bad(format!("id {id:?} is not that of key {:016x}", key.0)));
                }
                table.ids.insert(key, id.to_string());
            }
            table.entries.insert(key, (StringEntry::new(text), message));
        }
        if !texts.finished() || !ids.finished() {
            return Err(bad("text no string uses"));
        }
        Ok(table)
    }
}

/// Appends `piece` to `text` and its (`offset`, `len`) to `index`.
fn push_span(index: &mut Vec<u8>, text: &mut String, piece: &str) -> Result<(), UiError> {
    let end = text.len() + piece.len();
    if end > MAX_FILE {
        return Err(bad(format!("over {MAX_FILE} bytes of text")));
    }
    // Both are at most `end`, which is under 64 MiB.
    index.extend((text.len() as u32).to_le_bytes());
    index.extend((piece.len() as u32).to_le_bytes());
    text.push_str(piece);
    Ok(())
}
