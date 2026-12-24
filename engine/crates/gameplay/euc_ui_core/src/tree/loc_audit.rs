//! The localisation audit of the open screens (UI-35): what a player of one locale would see
//! wrong on them, found without changing what the tree shows.

use std::collections::BTreeSet;

use euc_reflect::LocKey;

use super::{UiNodeId, UiTree};
use crate::draw::DrawList;
use crate::geom::Size;
use crate::style::{Display, States};
use crate::widget::{MeasureCx, PaintCx};
use crate::UiError;

/// Pixels a text may pass its box by before it counts: layout rounds boxes to whole pixels.
const OVERFLOW_SLACK: f32 = 1.0;

/// What is wrong with one text of a screen.
#[derive(Clone, Debug, PartialEq)]
pub enum LocAuditKind {
    /// The locale and its CLDR parents lack the key: the source table's text shows, or `⟦id⟧`
    /// when no table has it.
    MissingKey,
    /// The text is bigger than the box its widget gives it.
    Overflow {
        /// The text's size, in pixels.
        need: Size,
        /// The box's size, in pixels.
        room: Size,
    },
    /// Characters no font in the chain has, each once.
    MissingGlyphs(Vec<char>),
}

impl LocAuditKind {
    /// The kind's name in tools and reports.
    pub fn name(&self) -> &'static str {
        match self {
            LocAuditKind::MissingKey => "missing_key",
            LocAuditKind::Overflow { .. } => "overflow",
            LocAuditKind::MissingGlyphs(_) => "missing_glyphs",
        }
    }
}

/// One finding of [`UiTree::loc_audit`].
#[derive(Clone, Debug, PartialEq)]
pub struct LocAuditIssue {
    pub node: UiNodeId,
    /// The string's id (its hash in hex when no table has it); `None` for text that comes from
    /// no table, such as a name.
    pub key: Option<String>,
    /// The text as it shows in the locale.
    pub text: String,
    pub kind: LocAuditKind,
}

/// What [`UiTree::loc_audit`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocAudit {
    /// The normalised tag audited; empty for a tree with no string table.
    pub locale: String,
    /// Different string keys the open screens use.
    pub keys: usize,
    /// In tree order.
    pub issues: Vec<LocAuditIssue>,
}

impl UiTree {
    /// Audits the visible screens in `locale` (`None`: the current one): keys the locale
    /// lacks, texts bigger than their boxes, and characters no font has. The screens are laid
    /// out in that locale and put back, so the locale, what
    /// [`Strings::take_missing`](crate::Strings::take_missing) reports and the glyph atlas do
    /// not change. Bindings and input do not run: values are those of the last update.
    ///
    /// Overflow is checked against the box a widget gives its text: wrapped text by its height,
    /// a label on one line by its width, and by the width its widget asks for beside a slider's
    /// track or a choice's value. Text a player types may scroll, so it is not checked. A text
    /// that shows because the locale lacks it is checked too, as a player sees it.
    ///
    /// A locale none of whose CLDR chain is loaded is [`UiError::UnknownLocale`].
    pub fn loc_audit(&mut self, locale: Option<&str>) -> Result<LocAudit, UiError> {
        let locale = self.strings.begin_audit(locale)?;
        let text = self.text.begin_probe();
        self.restyle();
        self.remeasure_all();
        self.relayout();
        let mut audit = LocAudit {
            locale: self.strings.locale().to_string(),
            ..LocAudit::default()
        };
        let mut keys = BTreeSet::new();
        let mut stack = self.visible_screens();
        stack.reverse();
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if node.style.display == Display::None {
                continue;
            }
            stack.extend(node.children.iter().rev());
            self.audit_node(i, &mut keys, &mut audit.issues);
        }
        audit.keys = keys.len();
        self.text.end_probe(text);
        self.strings.end_audit(locale);
        self.remeasure_all();
        self.relayout();
        Ok(audit)
    }

    fn audit_node(&mut self, i: u32, keys: &mut BTreeSet<LocKey>, issues: &mut Vec<LocAuditIssue>) {
        let id = self.id_of(i);
        let content = self.content_rect(i);
        let scale = self.desc.scale;
        let node = &self.nodes[i as usize];
        // Layout formatted every node's text; from here on only this node's is recorded.
        self.strings.take_uses();
        let natural = if node.widget.is_container() {
            Size { w: 0.0, h: 0.0 }
        } else {
            let mut cx = MeasureCx {
                text: &mut self.text,
                strings: &self.strings,
                style: &node.style,
                scale,
            };
            node.widget.measure(&mut cx, None)
        };
        let mut list = DrawList::new();
        node.widget.paint(&mut PaintCx {
            list: &mut list,
            text: &mut self.text,
            strings: &self.strings,
            style: &node.style,
            states: States::default(),
            rect: node.rect,
            content,
            scale,
        });
        let drawn = self.text.take_probed();
        let shown = self.strings.take_uses();
        let label = node.widget.label().map(|t| t.resolve(&self.strings));
        // Spoken, not drawn: its key counts, its size and glyphs do not.
        if let Some(name) = &node.a11y_label {
            name.resolve(&self.strings);
        }
        let spoken = self.strings.take_uses();

        let mut seen = BTreeSet::new();
        for used in shown.iter().chain(&spoken) {
            keys.insert(used.key);
            if used.missing && seen.insert(used.key) {
                issues.push(LocAuditIssue {
                    node: id,
                    key: Some(self.strings.id_text(used.key)),
                    text: used.text.clone(),
                    kind: LocAuditKind::MissingKey,
                });
            }
        }

        let source = |text: &str| shown.iter().find(|u| u.text == text);
        let mut seen = BTreeSet::new();
        for d in &drawn {
            let used = source(&d.text);
            // `⟦id⟧` is already a missing key.
            if used.is_some_and(|u| u.undefined) || (used.is_none() && node.widget.accepts_text()) {
                continue;
            }
            let room = Size {
                w: d.area.w,
                h: d.area.h,
            };
            let overflow = if d.wrap {
                (d.size.h > room.h + OVERFLOW_SLACK).then_some((d.size, room))
            } else if d.size.w > room.w + OVERFLOW_SLACK {
                Some((d.size, room))
            } else if label.as_ref() == Some(&d.text) && natural.w > content.w + OVERFLOW_SLACK {
                // It fits the row but runs into what the widget draws beside it.
                let beside = natural.w - d.size.w;
                let room = Size {
                    w: (content.w - beside).max(0.0),
                    h: room.h,
                };
                Some((d.size, room))
            } else {
                None
            };
            if let Some((need, room)) = overflow
                && seen.insert(&d.text)
            {
                issues.push(LocAuditIssue {
                    node: id,
                    key: used.map(|u| self.strings.id_text(u.key)),
                    text: d.text.clone(),
                    kind: LocAuditKind::Overflow { need, room },
                });
            }
        }

        let font = self
            .text
            .find_font(&node.style.font_family, node.style.font_weight);
        let mut seen = BTreeSet::new();
        // Formatted texts first: a choice formats options it is not showing.
        let texts = shown
            .iter()
            .filter(|u| !u.undefined)
            .map(|u| &u.text)
            .chain(drawn.iter().map(|d| &d.text));
        for text in texts {
            let used = source(text);
            if used.is_some_and(|u| u.undefined) || !seen.insert(text) {
                continue;
            }
            let chars = self.text.uncovered(font, text);
            if !chars.is_empty() {
                issues.push(LocAuditIssue {
                    node: id,
                    key: used.map(|u| self.strings.id_text(u.key)),
                    text: text.clone(),
                    kind: LocAuditKind::MissingGlyphs(chars),
                });
            }
        }
    }
}
