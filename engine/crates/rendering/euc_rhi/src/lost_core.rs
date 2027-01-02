//! The breadcrumbs' backend-neutral half (RHI-08, RHI-32, moved here by RHI-12c): the passes a
//! command list records ([`PassMarks`]), the ring that keeps them by submit ([`BreadcrumbRing`]),
//! and what both say when the device is lost ([`LostSnapshot`]), which
//! [`crate::DeviceLostInfo::new`] turns into a report.
//!
//! `euc_rhi` knows only which submits finished. `euc_rhi_vulkan` also has the GPU mark each pass as
//! it begins and ends, and gives each its [`PassProgress`]. Not used outside the RHI's backends.

use std::collections::VecDeque;

use crate::command::PassMark;
use crate::pipeline::PipelineHandle;

/// Submits whose passes a device keeps for its loss report.
pub const BREADCRUMB_SUBMITS: usize = 64;

/// How far the GPU had got with a pass when the device was lost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PassProgress {
    /// Not known: only whole submits are (`wgpu`), or the pass had no mark.
    #[default]
    Unknown,
    /// The GPU had not come to it.
    Queued,
    /// Begun and not finished.
    Started,
    Finished,
}

impl PassProgress {
    /// Its name in the crash report.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Queued => "queued",
            Self::Started => "started",
            Self::Finished => "finished",
        }
    }
}

/// A command list's breadcrumbs. Cleared, the marks stay as spares, so a later list of passes like
/// these allocates nothing (RHI-32).
#[derive(Default)]
pub struct PassMarks {
    marks: Vec<PassMark>,
    len: usize,
}

impl PassMarks {
    /// The marks, in recording order.
    pub fn list(&self) -> &[PassMark] {
        &self.marks[..self.len]
    }

    /// Records a pass.
    pub fn push(&mut self, name: &str) {
        match self.marks.get_mut(self.len) {
            Some(mark) => {
                mark.name.clear();
                mark.name.push_str(name);
                mark.pipelines.clear();
                mark.dropped = 0;
            }
            None => self.marks.push(PassMark {
                name: name.to_owned(),
                pipelines: Vec::new(),
                dropped: 0,
            }),
        }
        self.len += 1;
    }

    /// Notes that the newest pass bound `pipeline`.
    pub fn note(&mut self, pipeline: PipelineHandle) {
        if let Some(mark) = self.marks[..self.len].last_mut()
            && mark.pipelines.last() != Some(&pipeline)
        {
            mark.note(pipeline);
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    #[cfg(test)]
    pub(crate) fn kept(&self) -> &[PassMark] {
        &self.marks
    }

    fn copy_in(&mut self, pass: &PassMark) {
        match self.marks.get_mut(self.len) {
            Some(kept) => kept.copy_from(pass),
            None => self.marks.push(pass.clone()),
        }
        self.len += 1;
    }
}

/// One submit's breadcrumbs, with what its backend keeps to find each pass's progress (`P`).
#[derive(Default)]
pub struct SubmitMarks<P> {
    pub serial: u64,
    pub marks: PassMarks,
    /// Beside the marks, one each.
    pub places: Vec<P>,
}

/// The breadcrumbs of the last [`BREADCRUMB_SUBMITS`] submits, oldest first. Once full, a submit's
/// are copied over the oldest's, so they allocate nothing when they have grown to fit (RHI-32).
pub struct BreadcrumbRing<P = ()>(VecDeque<SubmitMarks<P>>);

impl<P> Default for BreadcrumbRing<P> {
    fn default() -> Self {
        Self(VecDeque::with_capacity(BREADCRUMB_SUBMITS))
    }
}

impl<P: Default> BreadcrumbRing<P> {
    /// Keeps the passes of the submit at `serial`.
    pub fn push<'a>(&mut self, serial: u64, passes: impl IntoIterator<Item = (&'a PassMark, P)>) {
        let mut slot = if self.0.len() >= BREADCRUMB_SUBMITS {
            self.0.pop_front().unwrap_or_default()
        } else {
            SubmitMarks::default()
        };
        slot.serial = serial;
        slot.marks.clear();
        slot.places.clear();
        for (pass, place) in passes {
            slot.marks.copy_in(pass);
            slot.places.push(place);
        }
        self.0.push_back(slot);
    }

    /// Takes back the newest submit's, which was not made after all.
    pub fn forget_newest(&mut self) {
        self.0.pop_back();
    }

    /// The submits kept, oldest first.
    pub fn submits(&self) -> impl DoubleEndedIterator<Item = &SubmitMarks<P>> + ExactSizeIterator {
        self.0.iter()
    }

    /// Every submit's passes, each with the progress `of` finds.
    pub fn snapshot(&self, of: impl Fn(&P) -> PassProgress) -> Vec<LostSubmit> {
        self.0
            .iter()
            .map(|submit| LostSubmit {
                serial: submit.serial,
                passes: submit
                    .marks
                    .list()
                    .iter()
                    .cloned()
                    .zip(submit.places.iter().map(&of))
                    .collect(),
            })
            .collect()
    }
}

/// One submit of a lost device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LostSubmit {
    pub serial: u64,
    pub passes: Vec<(PassMark, PassProgress)>,
}

/// The timeline when the device was lost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LostSnapshot {
    pub reason: String,
    /// The newest serial the GPU had finished.
    pub completed: u64,
    /// The newest serial submitted.
    pub submitted: u64,
    /// The submits still known, oldest first.
    pub submits: Vec<LostSubmit>,
}
