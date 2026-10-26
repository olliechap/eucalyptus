//! The skin table's layers, made off the render thread (CHAR-14).
//!
//! A layer takes most of a second to integrate in a release build, so [`LutJobs::request`]
//! makes each distinct mean free path once on a thread of its own, and the feature's `prepare`
//! writes a layer when its path is ready and differs from what the layer holds. Until every
//! layer has been written once the table is not handed to lighting, which then shades skin with
//! the plain clamped cosine; a layer whose family changes keeps its old texels until the new
//! ones are ready.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::skin::skin_lut_layer;

#[derive(Default)]
struct Jobs {
    /// Finished layers as `Rgba16Float` bytes, by mean free path.
    ready: Vec<([f32; 3], Arc<Vec<u8>>)>,
    pending: Vec<[f32; 3]>,
}

/// The layers asked for, shared by the handle and its threads.
#[derive(Clone, Default)]
pub(crate) struct LutJobs(Arc<(Mutex<Jobs>, Condvar)>);

impl LutJobs {
    fn lock(&self) -> MutexGuard<'_, Jobs> {
        self.0 .0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts making the layer of `path` unless it is made or being made.
    pub(crate) fn request(&self, path: [f32; 3]) {
        {
            let mut jobs = self.lock();
            if jobs.pending.contains(&path) || jobs.ready.iter().any(|(p, _)| *p == path) {
                return;
            }
            jobs.pending.push(path);
        }
        let jobs = self.clone();
        let spawned = std::thread::Builder::new()
            .name("char.skin_lut".into())
            .spawn(move || jobs.make(path));
        if spawned.is_err() {
            // No thread to be had: make it here rather than never.
            self.make(path);
        }
    }

    fn make(&self, path: [f32; 3]) {
        let texels: Vec<u8> = skin_lut_layer(path)
            .iter()
            .flat_map(|t| [t[0], t[1], t[2], 1.0])
            .flat_map(|v| euc_rhi::f32_to_f16(v).to_le_bytes())
            .collect();
        let mut jobs = self.lock();
        jobs.pending.retain(|p| *p != path);
        jobs.ready.push((path, Arc::new(texels)));
        self.0 .1.notify_all();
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
        while !jobs.pending.is_empty() {
            jobs = self.0 .1.wait(jobs).unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(crate) fn pending(&self) -> usize {
        self.lock().pending.len()
    }
}
