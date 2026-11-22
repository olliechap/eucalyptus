//! A name-entry model with no widgets: a keyboard-style grid of letters the player moves a
//! cursor over, typing a name up to a length, with keys to change case, delete and finish.
//! Games that draw their own screens (on a pixel canvas, say) keep one and draw its keys.

use crate::MenuCursor;

/// One key of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKey {
    /// Types this character (its other case on the lower-case page, when it has one).
    Char(char),
    /// Switches between upper and lower case.
    Case,
    /// Deletes the last character.
    Delete,
    /// Finishes the name.
    Done,
}

/// What a press did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryPress {
    Typed(char),
    /// The name is at its longest; nothing was typed.
    Full,
    Deleted,
    /// Nothing to delete.
    Empty,
    CaseChanged,
    /// The player finished; the name is [`NameEntry::name`].
    Done,
}

/// A name being typed on a grid of keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameEntry {
    keys: Vec<EntryKey>,
    columns: usize,
    cursor: MenuCursor,
    name: String,
    max_len: usize,
    lower: bool,
}

impl NameEntry {
    /// A grid of `keys`, `columns` to a row, for a name of up to `max_len` characters.
    pub fn new(keys: Vec<EntryKey>, columns: usize, max_len: usize) -> Self {
        let cursor = MenuCursor::grid(keys.len(), columns);
        Self {
            keys,
            columns: columns.max(1),
            cursor,
            name: String::new(),
            max_len,
            lower: false,
        }
    }

    /// The usual layout: A to Z and some punctuation nine to a row, then a done key, with the
    /// case key alone on the last row.
    pub fn letters(max_len: usize) -> Self {
        let mut keys: Vec<EntryKey> = ('A'..='Z').map(EntryKey::Char).collect();
        keys.extend([' ', '-', '?', '!', '/', '.', ',', '\''].map(EntryKey::Char));
        keys.push(EntryKey::Char('&'));
        keys.push(EntryKey::Done);
        keys.push(EntryKey::Case);
        Self::new(keys, 9, max_len)
    }

    /// Starts from `name` (cut to the longest allowed).
    pub fn with_name(mut self, name: &str) -> Self {
        self.name = name.chars().take(self.max_len).collect();
        self
    }

    /// The name typed so far.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn max_len(&self) -> usize {
        self.max_len
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    /// Whether the letters show in lower case.
    pub fn lower(&self) -> bool {
        self.lower
    }

    /// The keys, in grid order.
    pub fn keys(&self) -> &[EntryKey] {
        &self.keys
    }

    /// The selected key's place in [`NameEntry::keys`].
    pub fn index(&self) -> usize {
        self.cursor.index()
    }

    /// What a key types on the current page.
    pub fn shown(&self, key: EntryKey) -> Option<char> {
        match key {
            EntryKey::Char(c) if self.lower => c.to_lowercase().next(),
            EntryKey::Char(c) => Some(c),
            _ => None,
        }
    }

    /// Moves the cursor (each of `dx`, `dy` is -1, 0 or 1). Returns whether it moved.
    pub fn step(&mut self, dx: i32, dy: i32) -> bool {
        self.cursor.step(dx, dy)
    }

    /// Puts the cursor on the done key, as a full name does in many games.
    pub fn select_done(&mut self) {
        if let Some(i) = self.keys.iter().position(|k| *k == EntryKey::Done) {
            self.cursor.select(i);
        }
    }

    /// Presses the selected key.
    pub fn press(&mut self) -> EntryPress {
        match self.keys.get(self.cursor.index()).copied() {
            Some(EntryKey::Char(c)) => {
                if self.name.chars().count() >= self.max_len {
                    return EntryPress::Full;
                }
                let c = self.shown(EntryKey::Char(c)).unwrap_or(c);
                self.name.push(c);
                if self.name.chars().count() >= self.max_len {
                    self.select_done();
                }
                EntryPress::Typed(c)
            }
            Some(EntryKey::Case) => {
                self.lower = !self.lower;
                EntryPress::CaseChanged
            }
            Some(EntryKey::Delete) => self.delete(),
            Some(EntryKey::Done) | None => EntryPress::Done,
        }
    }

    /// Deletes the last character (the back button, say).
    pub fn delete(&mut self) -> EntryPress {
        if self.name.pop().is_some() {
            EntryPress::Deleted
        } else {
            EntryPress::Empty
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_stops_at_the_length_and_goes_to_done() {
        let mut e = NameEntry::letters(3);
        assert_eq!(e.press(), EntryPress::Typed('A'));
        e.step(1, 0);
        assert_eq!(e.press(), EntryPress::Typed('B'));
        e.step(0, 1);
        assert_eq!(e.press(), EntryPress::Typed('K'));
        assert_eq!(e.name(), "ABK");
        assert_eq!(e.keys()[e.index()], EntryKey::Done);
        assert_eq!(e.press(), EntryPress::Done);
        assert_eq!(e.delete(), EntryPress::Deleted);
        assert_eq!(e.name(), "AB");
    }

    #[test]
    fn the_case_key_types_lower_case_and_sits_on_the_last_row() {
        // A neutral name and length (VER-22: no side game's default name).
        let mut e = NameEntry::letters(8).with_name("ADA");
        for _ in 0..5 {
            e.step(0, 1);
        }
        assert_eq!(e.keys()[e.index()], EntryKey::Case);
        assert_eq!(e.press(), EntryPress::CaseChanged);
        assert!(e.lower());
        for _ in 0..5 {
            e.step(0, -1);
        }
        assert_eq!(e.press(), EntryPress::Typed('a'));
        assert_eq!(e.name(), "ADAa");
        let mut empty = NameEntry::letters(8);
        assert_eq!(empty.delete(), EntryPress::Empty);
    }
}
