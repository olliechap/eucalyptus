//! The game UI's clipboard and the system's (PLAT-07): a `UiTree` copies and pastes through its
//! own clipboard text, and the client keeps that in step with the OS clipboard. The OS
//! clipboard is read only when a paste key arrives, never every frame, and written when the
//! tree's text changes. Where the OS clipboard cannot open (no display, a screenshot run), the
//! UI keeps its own, and that is said once.

use euc_platform::Clipboard;
use euc_ui::{EditKey, TextEdit, UiFrameInput, UiTree};

pub(crate) struct ClipboardSync {
    clipboard: Clipboard,
    /// The text both sides last agreed on.
    synced: String,
}

impl ClipboardSync {
    /// The OS clipboard, or with `in_memory` (an offscreen run) the UI's own.
    pub(crate) fn new(program: &str, in_memory: bool) -> Self {
        let clipboard = if in_memory {
            Clipboard::in_memory()
        } else {
            Clipboard::open().unwrap_or_else(|e| {
                report!(
                    "{program}: no system clipboard ({e}): copy and paste stay inside the game"
                );
                Clipboard::in_memory()
            })
        };
        Self {
            clipboard,
            synced: String::new(),
        }
    }

    /// Before the tree's update: on a paste key, the OS clipboard's text becomes the tree's.
    pub(crate) fn before(&mut self, ui: &mut UiTree, input: &UiFrameInput) {
        let pastes = input.text.iter().any(|edit| {
            matches!(
                edit,
                TextEdit::Key {
                    key: EditKey::Paste,
                    ..
                }
            )
        });
        if !pastes {
            return;
        }
        if let Ok(Some(text)) = self.clipboard.get_text() {
            ui.set_clipboard(text.clone());
            self.synced = text;
        }
    }

    /// After the tree's update: text the tree copied goes to the OS clipboard.
    pub(crate) fn after(&mut self, ui: &UiTree) {
        if ui.clipboard() == self.synced {
            return;
        }
        self.synced = ui.clipboard().to_owned();
        if let Err(e) = self.clipboard.set_text(&self.synced) {
            report!("clipboard: {e}");
        }
    }

    #[cfg(test)]
    pub(crate) fn clipboard_mut(&mut self) -> &mut Clipboard {
        &mut self.clipboard
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ui::UiRootDesc;

    fn paste() -> UiFrameInput {
        UiFrameInput {
            text: vec![TextEdit::Key {
                key: EditKey::Paste,
                select: false,
            }],
            ..UiFrameInput::default()
        }
    }

    #[test]
    fn the_tree_and_the_system_clipboard_stay_in_step() {
        let mut sync = ClipboardSync::new("test", true);
        let mut ui = UiTree::new(UiRootDesc::default());
        // Copied in another program: read only on a paste key.
        sync.clipboard_mut().set_text("from outside").unwrap();
        sync.before(&mut ui, &UiFrameInput::default());
        assert_eq!(ui.clipboard(), "");
        sync.before(&mut ui, &paste());
        assert_eq!(ui.clipboard(), "from outside");
        // Copied in the game: written out after the update.
        ui.set_clipboard("from the game");
        sync.after(&ui);
        assert_eq!(
            sync.clipboard_mut().get_text().unwrap().as_deref(),
            Some("from the game")
        );
    }
}
