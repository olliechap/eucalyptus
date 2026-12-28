//! Static batches prepared off the tick thread (TERR-03): the job half of a cell's colliders,
//! whatever they are.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::World;
use euc_kernel::{JobDesc, JobHandle, JobMode, JobSystem, TaskPriority};
use euc_memory::MemTag;
use euc_physics::{PreparedStaticBatch, SimJobs};

const FREE_JOB: JobDesc = JobDesc {
    name: "euc.terrain.collider_free",
    priority: TaskPriority::Background,
    tag: MemTag::Physics,
};

/// Where a preparing job leaves its batch.
#[derive(Default)]
pub(crate) struct Slot {
    result: Mutex<Option<Result<PreparedStaticBatch, String>>>,
    /// Its owner was dropped: a job that has not started does nothing.
    cancelled: AtomicBool,
}

pub(crate) enum Batch {
    Preparing(Arc<Slot>, JobHandle),
    Ready(PreparedStaticBatch),
}

impl Batch {
    /// Starts `make` as a job, or runs it here when there is no pool to do it.
    pub(crate) fn start(
        desc: JobDesc,
        make: impl FnOnce() -> Result<PreparedStaticBatch, String> + Send + 'static,
        world: &World,
    ) -> Result<Batch, String> {
        let Some(jobs) = pool(world) else {
            return Ok(Batch::Ready(make()?));
        };
        let slot = Arc::new(Slot::default());
        let to = Arc::clone(&slot);
        let job = jobs.spawn(desc, move || {
            if !to.cancelled.load(Ordering::Relaxed) {
                let result = make();
                *to.result.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            }
        });
        Ok(Batch::Preparing(slot, job))
    }

    /// Takes the job's result if it has ended. `Ok(false)` while it runs.
    pub(crate) fn poll(&mut self) -> Result<bool, String> {
        let Batch::Preparing(slot, job) = self else {
            return Ok(true);
        };
        if !job.is_done() {
            return Ok(false);
        }
        let result = slot
            .result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let batch = result.unwrap_or_else(|| Err("the job preparing it panicked".into()))?;
        *self = Batch::Ready(batch);
        Ok(true)
    }
}

/// The world's pool, if it runs jobs nobody waits for.
fn pool(world: &World) -> Option<&JobSystem> {
    let jobs = &world.resource::<SimJobs>()?.0;
    (jobs.worker_count() > 0 && jobs.mode() == JobMode::Normal).then_some(jobs)
}

/// Drops a batch that is not in the physics world, on a job where one can.
pub(crate) fn free(batch: Batch, world: &World) {
    if let Batch::Preparing(slot, _) = &batch {
        // Now, not when the job gets to it: the job may be waiting in the same queue.
        slot.cancelled.store(true, Ordering::Relaxed);
    }
    if let Some(jobs) = pool(world) {
        let _ = jobs.spawn(FREE_JOB, move || drop(batch));
    }
}
