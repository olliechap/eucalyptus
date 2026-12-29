//! Static batches prepared off the tick thread (TERR-03): the job half of a cell's colliders,
//! whatever they are.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::World;
use euc_kernel::{JobDesc, JobHandle, JobMode, JobSystem, TaskPriority};
use euc_memory::MemTag;
use euc_physics::{PhysicsError, RegionGrid, SimJobs};

const FREE_JOB: JobDesc = JobDesc {
    name: "euc.terrain.collider_free",
    priority: TaskPriority::Background,
    tag: MemTag::Physics,
};

/// Why physics makes no batch of `what`, which it was given for `regions`.
pub(crate) fn no_collider(what: &str, err: &PhysicsError, regions: Option<&RegionGrid>) -> String {
    match regions {
        None => format!("no collider for {what}: {err}"),
        Some(regions) => format!(
            "no collider for {what}: {err} (`physics.region_size_m` is {} m here, and must be a \
             whole number of the world's leaf cells, counted from its corner)",
            regions.size_m
        ),
    }
}

/// Where a preparing job leaves what it made.
pub(crate) struct Slot<T> {
    result: Mutex<Option<Result<T, String>>>,
    /// Its owner was dropped: a job that has not started does nothing.
    cancelled: AtomicBool,
}

/// What a job makes a `Made` from, copied on the tick thread.
pub(crate) trait Prepare: Send + 'static {
    type Made: Send + 'static;
    fn prepare(self) -> Result<Self::Made, String>;
}

/// A `T` that a job makes: a prepared batch, and what its owner keeps beside it.
pub(crate) enum Batch<T> {
    Preparing(Arc<Slot<T>>, JobHandle),
    Ready(T),
}

impl<T: Send + 'static> Batch<T> {
    /// Starts a job that makes `source` into the `T`, or does it here when there is no pool.
    pub(crate) fn start(
        desc: JobDesc,
        source: impl Prepare<Made = T>,
        world: &World,
    ) -> Result<Batch<T>, String> {
        let Some(jobs) = pool(world) else {
            return Ok(Batch::Ready(source.prepare()?));
        };
        let slot = Arc::new(Slot {
            result: Mutex::new(None),
            cancelled: AtomicBool::new(false),
        });
        let to = Arc::clone(&slot);
        let job = jobs.spawn(desc, move || {
            if !to.cancelled.load(Ordering::Relaxed) {
                let result = source.prepare();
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
pub(crate) fn free<T: Send + 'static>(batch: Batch<T>, world: &World) {
    if let Batch::Preparing(slot, _) = &batch {
        // Now, not when the job gets to it: the job may be waiting in the same queue.
        slot.cancelled.store(true, Ordering::Relaxed);
    }
    if let Some(jobs) = pool(world) {
        let _ = jobs.spawn(FREE_JOB, move || drop(batch));
    }
}
