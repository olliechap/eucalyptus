//! The skin table's layers, made off the render thread (CHAR-14).
//!
//! A layer takes most of a second to integrate in a release build, so [`LutJobs::request`]
//! makes each distinct mean free path once on a thread of its own, and the feature's `prepare`
//! writes a layer when its path is ready and differs from what the layer holds. Until every
//! layer has been written once the table is not handed to lighting, which then shades skin with
//! the plain clamped cosine; a layer whose family changes keeps its old texels until the new
//! ones are ready.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::skin::{skin_lut_layer, SKIN_LUT_FAMILIES};

/// The slot of the shared default path's job, after one slot per family.
pub(crate) const DEFAULT_SLOT: usize = SKIN_LUT_FAMILIES as usize;

/// How a layer's texels are made: [`skin_layer_texels`], or a cheap stand-in in tests.
type MakeLayer = fn([f32; 3]) -> Vec<u8>;

struct Jobs {
    /// Finished layers as `Rgba16Float` bytes, by mean free path.
    ready: Vec<([f32; 3], Arc<Vec<u8>>)>,
    /// The job running for each slot (a family's layer, or the default path), at most one a
    /// slot, so a path changed every frame cannot start a thread a frame (CHAR-17).
    running: Vec<(usize, [f32; 3])>,
    /// The latest path asked for a slot while its job runs; it starts when that job ends.
    queued: Vec<(usize, [f32; 3])>,
    make: MakeLayer,
}

/// The layers asked for, shared by the handle and its threads.
#[derive(Clone)]
pub(crate) struct LutJobs(Arc<(Mutex<Jobs>, Condvar)>);

impl Default for LutJobs {
    fn default() -> Self {
        Self::with_maker(skin_layer_texels)
    }
}

/// The skin table layer of `path` as `Rgba16Float` bytes.
fn skin_layer_texels(path: [f32; 3]) -> Vec<u8> {
    skin_lut_layer(path)
        .iter()
        .flat_map(|t| [t[0], t[1], t[2], 1.0])
        .flat_map(|v| euc_rhi::f32_to_f16(v).to_le_bytes())
        .collect()
}

/// A mean free path the table can be made from: finite and positive in every channel. Paths
/// are compared with `==`, so a NaN one would never match and be asked for every frame.
pub(crate) fn valid_path(path: [f32; 3]) -> bool {
    path.iter().all(|v| v.is_finite() && *v > 0.0)
}

impl LutJobs {
    fn with_maker(make: MakeLayer) -> Self {
        Self(Arc::new((
            Mutex::new(Jobs {
                ready: Vec::new(),
                running: Vec::new(),
                queued: Vec::new(),
                make,
            }),
            Condvar::new(),
        )))
    }

    fn lock(&self) -> MutexGuard<'_, Jobs> {
        self.0 .0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks for the layer of `path` for `slot` (a family, or [`DEFAULT_SLOT`]) unless it is
    /// made or being made. A slot runs one job at a time; asking again while it runs replaces
    /// what it makes next, so the latest path wins. Invalid paths are ignored.
    pub(crate) fn request(&self, slot: usize, path: [f32; 3]) {
        if !valid_path(path) {
            return;
        }
        {
            let mut jobs = self.lock();
            if jobs.ready.iter().any(|(p, _)| *p == path)
                || jobs.running.iter().any(|(_, p)| *p == path)
            {
                jobs.queued.retain(|(s, _)| *s != slot);
                return;
            }
            if jobs.running.iter().any(|(s, _)| *s == slot) {
                jobs.queued.retain(|(s, _)| *s != slot);
                jobs.queued.push((slot, path));
                return;
            }
            jobs.running.push((slot, path));
        }
        self.start(slot, path);
    }

    fn start(&self, slot: usize, path: [f32; 3]) {
        let jobs = self.clone();
        let spawned = std::thread::Builder::new()
            .name("char.skin_lut".into())
            .spawn(move || jobs.make(slot, path));
        if spawned.is_err() {
            // No thread to be had: make it here rather than never.
            self.make(slot, path);
        }
    }

    fn make(&self, slot: usize, path: [f32; 3]) {
        let make = self.lock().make;
        let texels = make(path);
        let next = {
            let mut jobs = self.lock();
            jobs.running.retain(|job| *job != (slot, path));
            if !jobs.ready.iter().any(|(p, _)| *p == path) {
                jobs.ready.push((path, Arc::new(texels)));
            }
            let next = jobs
                .queued
                .iter()
                .position(|(s, _)| *s == slot)
                .map(|i| jobs.queued.remove(i).1)
                .filter(|p| {
                    !jobs.ready.iter().any(|(r, _)| r == p)
                        && !jobs.running.iter().any(|(_, r)| r == p)
                });
            if let Some(next) = next {
                jobs.running.push((slot, next));
            }
            self.0 .1.notify_all();
            next
        };
        if let Some(next) = next {
            self.start(slot, next);
        }
    }

    /// The layer of `path`, when it is ready.
    pub(crate) fn get(&self, path: [f32; 3]) -> Option<Arc<Vec<u8>>> {
        let jobs = self.lock();
        jobs.ready
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, texels)| texels.clone())
    }

    /// Forgets finished layers no family uses any more.
    pub(crate) fn retain(&self, used: &[[f32; 3]]) {
        self.lock().ready.retain(|(p, _)| used.contains(p));
    }

    /// Blocks until every requested layer is made.
    pub(crate) fn wait(&self) {
        let mut jobs = self.lock();
        while !jobs.running.is_empty() || !jobs.queued.is_empty() {
            jobs = self.0 .1.wait(jobs).unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(crate) fn pending(&self) -> usize {
        let jobs = self.lock();
        jobs.running.len() + jobs.queued.len()
    }

    #[cfg(test)]
    fn counts(&self) -> (usize, usize, usize) {
        let jobs = self.lock();
        (jobs.running.len(), jobs.queued.len(), jobs.ready.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static MADE: AtomicUsize = AtomicUsize::new(0);

    fn slow(path: [f32; 3]) -> Vec<u8> {
        MADE.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(20));
        path.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn a_nan_path_and_a_path_changed_every_frame_stay_bounded() {
        let jobs = LutJobs::with_maker(slow);
        // A NaN path is never asked for.
        jobs.request(0, [f32::NAN, 1.0, 1.0]);
        jobs.request(0, [0.0, 1.0, 1.0]);
        jobs.request(0, [-1.0, 1.0, f32::INFINITY]);
        assert_eq!(jobs.pending(), 0);
        let mut last = [1.0; 3];
        for frame in 0..1_000 {
            last = [1.0 + frame as f32, 1.0, 1.0];
            jobs.request(0, last);
            // What a prepare does: keep only the wanted layer.
            jobs.retain(&[last]);
            let (running, queued, ready) = jobs.counts();
            assert!(
                running <= 1 && queued <= 1,
                "frame {frame}: {running} {queued}"
            );
            assert!(ready <= 2, "frame {frame}: {ready} layers kept");
        }
        jobs.wait();
        jobs.retain(&[last]);
        assert!(jobs.get(last).is_some(), "the latest path wins");
        assert_eq!(jobs.counts(), (0, 0, 1));
        // A thread a job, at most two a slot, not one a frame.
        assert!(
            MADE.load(Ordering::SeqCst) < 200,
            "{}",
            MADE.load(Ordering::SeqCst)
        );
    }
}
