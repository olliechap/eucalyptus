//! Keeping a domain file's comments on save. Each adapter names the items of its file's lists
//! (a node by its id or name, a link by its two pins), and
//! [`euc_editor_graph::ron_comments`] ties every comment in the file to one of them, to a
//! field, or to the file's top or end. The adapter keeps the comments in the document's
//! `extra` and writes them back where they belong.

use std::collections::BTreeMap;

use euc_editor_graph::ron_comments::{self, FileComment};

/// The keys of each list field's items, in the order the file holds them.
pub(crate) type Keys = BTreeMap<&'static str, Vec<String>>;

/// The comments in `text`, its lists' items named by `keys`.
pub(crate) fn collect(text: &str, keys: &Keys) -> Vec<FileComment> {
    ron_comments::collect(text, |list, k| keys.get(list)?.get(k).cloned())
}

/// `text` with `comments` put back, its lists' items named by `keys`.
pub(crate) fn insert(text: &str, comments: &[FileComment], keys: &Keys) -> String {
    ron_comments::insert(text, comments, |list, key| {
        keys.get(list)?.iter().position(|k| k == key)
    })
}

/// A link's key: its two pins.
pub(crate) fn link_key(from: u64, from_pin: &str, to: u64, to_pin: &str) -> String {
    format!("{from}.{from_pin}>{to}.{to_pin}")
}

#[cfg(test)]
pub(crate) mod testing {
    use euc_editor_graph::{Graph, GraphDoc, GraphDocs};
    use euc_reflect::patch::Patch;

    /// Every `//` and `/* */` comment in a file, as written.
    pub fn file_comments(text: &str) -> Vec<String> {
        euc_editor_graph::ron_comments::collect(text, |_, _| None)
            .into_iter()
            .map(|c| c.text)
            .collect()
    }

    /// Opens `text` as `name` in a project folder the way the Graphs page does, applies the
    /// patches `edit` makes, saves, and returns what the file then holds.
    pub fn open_edit_save(
        name: &str,
        text: &str,
        edit: impl FnOnce(&Graph) -> Vec<Patch>,
    ) -> String {
        static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        crate::register();
        let run = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("euc-graph-comments-{}-{run}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(name), text).unwrap();
        let docs = GraphDocs::new(Some(root.clone()));
        let graph = docs.graph(name).unwrap();
        let mut value = docs.value(name).unwrap();
        for patch in edit(&graph) {
            patch.apply(&mut value).unwrap();
        }
        docs.insert(name, &GraphDoc::from_value(&value).unwrap());
        docs.save(name).unwrap();
        let saved = std::fs::read_to_string(root.join(name)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        saved
    }

    /// `text` with a comment on its own line before each line `before` names, and one at the
    /// end of each line `after` names. Returns the new text and the comments added.
    pub fn with_comments(
        text: &str,
        before: impl Fn(&str) -> Option<String>,
        after: impl Fn(&str) -> Option<String>,
    ) -> (String, Vec<String>) {
        let mut out = String::new();
        let mut added = Vec::new();
        for line in text.lines() {
            if let Some(c) = before(line) {
                let indent = &line[..line.len() - line.trim_start().len()];
                out.push_str(&format!("{indent}{c}\n"));
                added.push(c);
            }
            out.push_str(line);
            if let Some(c) = after(line) {
                out.push_str(&format!(" {c}"));
                added.push(c);
            }
            out.push('\n');
        }
        (out, added)
    }

    /// The line of `text` that holds `needle`.
    pub fn line_of(text: &str, needle: &str) -> usize {
        text.lines()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{needle} is in:\n{text}"))
    }
}
