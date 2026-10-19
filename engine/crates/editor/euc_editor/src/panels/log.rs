//! The output log: the studio's own `tracing` records, newest at the bottom.
//!
//! `euc_diagnostics` captures every event into a ring; this panel copies new records each
//! frame and draws only the rows on screen, so 20 000 lines cost what 30 do. Level chips and a
//! search narrow the list.

use egui::{pos2, vec2, Align2, Sense, Ui};
use euc_diagnostics::{CapturedRecord, LogLevel};

use crate::icons::Icon;
use crate::studio::Studio;
use crate::theme::{self, size};
use crate::widgets;

const KEEP: usize = euc_diagnostics::LogCapture::CAPACITY;
const ROW: f32 = 20.0;

pub struct State {
    records: Vec<CapturedRecord>,
    seen: u64,
    started_ms: u64,
    /// Shown levels: error, warning, info, debug.
    levels: [bool; 4],
    search: String,
    follow: bool,
    /// Indices of the rows that pass the filters, and what they were built from.
    shown: Vec<usize>,
    shown_key: (usize, u64, [bool; 4], String),
}

impl Default for State {
    fn default() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        Self {
            records: Vec::new(),
            seen: 0,
            started_ms: now,
            levels: [true, true, true, false],
            search: String::new(),
            follow: true,
            shown: Vec::new(),
            shown_key: (0, 0, [false; 4], String::new()),
        }
    }
}

fn level_index(level: LogLevel) -> usize {
    match level {
        LogLevel::Error => 0,
        LogLevel::Warn => 1,
        LogLevel::Info => 2,
        LogLevel::Debug => 3,
    }
}

impl State {
    /// Copies records captured since the last frame.
    pub fn pull(&mut self) {
        let capture = euc_diagnostics::log_capture();
        let new = capture.since(self.seen);
        if let Some(last) = new.last() {
            self.seen = last.seq;
        }
        self.records.extend(new);
        if self.records.len() > KEEP {
            let excess = self.records.len() - KEEP;
            self.records.drain(..excess);
        }
    }

    fn refilter(&mut self) {
        let key = (
            self.records.len(),
            self.records.last().map_or(0, |r| r.seq),
            self.levels,
            self.search.to_lowercase(),
        );
        if key == self.shown_key {
            return;
        }
        let query = key.3.clone();
        self.shown = self
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| self.levels[level_index(r.level)])
            .filter(|(_, r)| {
                query.is_empty()
                    || r.message.to_lowercase().contains(&query)
                    || r.target.to_lowercase().contains(&query)
                    || r.fields
                        .iter()
                        .any(|(_, v)| v.to_lowercase().contains(&query))
            })
            .map(|(at, _)| at)
            .collect();
        self.shown_key = key;
    }

    fn count(&self, level: usize) -> usize {
        self.records
            .iter()
            .filter(|r| level_index(r.level) == level)
            .count()
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let state = &mut studio.panels.log;
    state.pull();
    ui.horizontal(|ui| {
        for (at, name) in ["Errors", "Warnings", "Info", "Debug"].iter().enumerate() {
            let label = format!("{name} {}", state.count(at));
            if widgets::chip(ui, &label, state.levels[at]).clicked() {
                state.levels[at] = !state.levels[at];
            }
        }
        ui.add_space(6.0);
        widgets::search_field(ui, &mut state.search, "Search the log", 200.0);
        ui.add_space(6.0);
        if widgets::chip(ui, "Follow", state.follow)
            .on_hover_text("Keep the newest line in view")
            .clicked()
        {
            state.follow = !state.follow;
        }
    });
    ui.add_space(6.0);
    state.refilter();
    if state.shown.is_empty() {
        let (title, hint) = if state.records.is_empty() {
            (
                "Nothing logged yet",
                "The studio's own messages appear here as it works: saves, commands, undo and errors.",
            )
        } else {
            (
                "No lines match",
                "Turn on more levels or change the search.",
            )
        };
        widgets::empty_state(ui, Icon::Terminal, title, hint);
        return;
    }
    let started = state.started_ms;
    let total = state.shown.len();
    egui::ScrollArea::vertical()
        .id_salt("output_log")
        .auto_shrink([false, false])
        .stick_to_bottom(state.follow)
        .show_rows(ui, ROW, total, |ui, range| {
            for at in range {
                let Some(record) = state.shown.get(at).and_then(|i| state.records.get(*i)) else {
                    continue;
                };
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let (tag, color) = match record.level {
                    LogLevel::Error => ("ERROR", p.danger),
                    LogLevel::Warn => ("WARN", p.review),
                    LogLevel::Info => ("INFO", p.text2),
                    LogLevel::Debug => ("DEBUG", p.text3),
                };
                let seconds = record.time_ms.saturating_sub(started) as f64 / 1000.0;
                let painter = ui.painter();
                let mono = theme::mono(size::TINY);
                painter.text(
                    pos2(rect.left(), rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{seconds:>8.3}"),
                    mono.clone(),
                    p.text3,
                );
                painter.text(
                    pos2(rect.left() + 70.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    tag,
                    mono.clone(),
                    color,
                );
                let fields: Vec<String> = record
                    .fields
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect();
                let line = if fields.is_empty() {
                    record.message.clone()
                } else {
                    format!("{}  {}", record.message, fields.join(" "))
                };
                widgets::paint_truncated_centered(
                    painter,
                    pos2(rect.left() + 118.0, rect.center().y),
                    &line,
                    theme::body(size::SMALL),
                    if record.level == LogLevel::Debug {
                        p.text2
                    } else {
                        p.text
                    },
                    (rect.width() - 118.0).max(0.0),
                );
                response.on_hover_text(format!(
                    "{}\n{} seconds after the studio opened\n{}",
                    record.target, seconds, line
                ));
            }
        });
}
