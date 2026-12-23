//! Rows that follow a list by key (UI-44): the diff that templates' `each` uses, and
//! [`KeyedRows`] for rows a game builds in code.

use std::collections::BTreeMap;

use crate::tree::{UiNodeId, UiTree};
use crate::UiError;

/// A key and which of the rows with that key it is, so a repeated key still finds its row.
pub(crate) type Nth<K> = (K, u32);

/// The new rows, with what the old ones had, and what is left over.
pub(crate) type Paired<K, T> = (Vec<(Nth<K>, Option<T>)>, Vec<T>);

/// Pairs the new keys, in order, with the old rows they had. Returns them and the rows no key
/// asked for.
pub(crate) fn pair<K: Ord + Clone, T>(
    old: Vec<(Nth<K>, T)>,
    keys: impl IntoIterator<Item = K>,
) -> Paired<K, T> {
    let mut old: BTreeMap<Nth<K>, T> = old.into_iter().collect();
    let mut seen: BTreeMap<K, u32> = BTreeMap::new();
    let mut rows = Vec::new();
    for key in keys {
        let count = seen.entry(key.clone()).or_insert(0);
        let key = (key, *count);
        *count += 1;
        let had = old.remove(&key);
        rows.push((key, had));
    }
    (rows, old.into_values().collect())
}

/// Removes `gone` from the tree. Returns the place in `shown`, the rows as they were, of the
/// one that had focus.
pub(crate) fn remove_rows(
    tree: &mut UiTree,
    shown: &[UiNodeId],
    gone: &[UiNodeId],
) -> Option<usize> {
    let mut lost = None;
    for node in gone {
        if tree.holds_focus(*node) {
            lost = shown.iter().position(|n| n == node);
        }
        tree.remove(*node);
    }
    lost
}

/// Gives focus that was lost at place `lost` to the row there now, else to the last row.
pub(crate) fn pass_focus(tree: &mut UiTree, shown: &[UiNodeId], lost: Option<usize>) {
    if let Some(lost) = lost
        && let Some(last) = shown.last()
        && !shown.get(lost).is_some_and(|row| tree.hand_focus(*row))
    {
        tree.hand_focus(*last);
    }
}

/// Rows of a list built in code, one widget for each key. [`Self::sync`] builds the rows of
/// new keys, removes those of keys that went and puts the rest in order, so a row keeps its
/// widgets, focus and animations while its key is in the list. A template does the same with
/// `each`.
///
/// ```
/// # use euc_ui::{KeyedRows, Panel, ScreenLayer, Text, TextSource, UiRootDesc, UiTree};
/// # fn main() -> Result<(), euc_ui::UiError> {
/// # let mut ui = UiTree::new(UiRootDesc { width: 320.0, height: 180.0, scale: 1.0 });
/// # let (_, screen) = ui.push_screen(ScreenLayer::Hud);
/// let list = ui.insert(screen, Panel)?;
/// let mut rows = KeyedRows::new(list);
/// for players in [vec!["ann", "bo"], vec!["bo", "cy", "ann"]] {
///     rows.sync(&mut ui, players, |ui, name| {
///         ui.insert(list, Text::new(TextSource::Raw(name.to_string())))
///     })?;
/// }
/// assert_eq!(ui.children(list).len(), 3);
/// assert_eq!(ui.children(list)[0], rows.node(&"bo").unwrap());
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct KeyedRows<K> {
    parent: UiNodeId,
    after: Option<UiNodeId>,
    rows: Vec<(Nth<K>, UiNodeId)>,
}

impl<K: Clone + Ord> KeyedRows<K> {
    /// Rows at the start of `parent`'s children.
    pub fn new(parent: UiNodeId) -> Self {
        Self {
            parent,
            after: None,
            rows: Vec::new(),
        }
    }

    /// Puts the rows right after `sibling`, another child of the same parent.
    pub fn after(mut self, sibling: UiNodeId) -> Self {
        self.after = Some(sibling);
        self
    }

    /// Makes the rows follow `keys`. `make` builds a new key's row: it inserts one widget into
    /// the parent and returns it. A key given twice has two rows. When `make` fails the rows
    /// built so far stay, and the next call builds the rest. A row put anywhere else is an
    /// error; it stays where `make` put it, for the caller to remove.
    pub fn sync(
        &mut self,
        tree: &mut UiTree,
        keys: impl IntoIterator<Item = K>,
        mut make: impl FnMut(&mut UiTree, &K) -> Result<UiNodeId, UiError>,
    ) -> Result<(), UiError> {
        if !tree.is_alive(self.parent) {
            self.rows.clear();
            return Err(UiError::DeadNode);
        }
        let mut old = std::mem::take(&mut self.rows);
        old.retain(|(_, node)| tree.is_alive(*node));
        let before: Vec<UiNodeId> = old.iter().map(|(_, node)| *node).collect();
        let (rows, gone) = pair(old, keys);
        let lost = remove_rows(tree, &before, &gone);
        let mut result = Ok(());
        for (key, had) in rows {
            let node = match had {
                Some(node) => node,
                None if result.is_err() => continue,
                None => match make(tree, &key.0) {
                    Ok(node) if tree.parent(node) == Some(self.parent) => node,
                    Ok(_) => {
                        result = Err(UiError::Layout("a row goes into its list's parent".into()));
                        continue;
                    }
                    Err(err) => {
                        result = Err(err);
                        continue;
                    }
                },
            };
            self.rows.push((key, node));
        }
        let shown: Vec<UiNodeId> = self.rows.iter().map(|(_, node)| *node).collect();
        let placed = tree.reorder(self.parent, self.after, &shown);
        pass_focus(tree, &shown, lost);
        result.and(placed)
    }

    /// The row of `key`: the first one when it was given twice.
    pub fn node(&self, key: &K) -> Option<UiNodeId> {
        self.rows
            .iter()
            .find(|((k, _), _)| k == key)
            .map(|(_, node)| *node)
    }

    /// The key of the row that `node` is in, such as the node of a [`crate::UiCommand`].
    pub fn key(&self, tree: &UiTree, node: UiNodeId) -> Option<&K> {
        std::iter::successors(Some(node), |n| tree.parent(*n))
            .find_map(|n| self.rows.iter().find(|(_, row)| *row == n))
            .map(|((key, _), _)| key)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}
