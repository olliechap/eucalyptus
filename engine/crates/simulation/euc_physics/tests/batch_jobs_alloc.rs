//! PHYS-43, KERN-31: a warm batch on kernel jobs (`sweep_projectiles_on`, `batch_raycast`)
//! allocates nothing at all: not for its data, and, since KERN-31, not for its jobs, which
//! the kernel queues without a box or a completion, nor for the scope, whose state the pool
//! keeps. The pool is reserved for one batch's jobs first (`JobSystem::reserve`), so this
//! holds however the threads are scheduled. Its own test binary
//! without libtest's harness, so nothing else allocates on another thread while the counting
//! allocator counts.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{
    BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, Projectile, QueryFilter, Ray, ShapeRef,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

const COUNT: usize = 2_000;

fn main() {
    let mut world = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    for i in 0..20 {
        let body = world
            .create_body(&BodyDesc::fixed(wp(0.0, 0.0, -5.0 - f64::from(i))))
            .unwrap();
        world
            .attach_collider(
                body,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(20.0, 20.0, 0.005))),
            )
            .unwrap();
    }
    let q = world.query();
    let batch: Vec<Projectile> = (0..COUNT)
        .map(|i| {
            let a = (i as f32 / COUNT as f32 - 0.5) * std::f32::consts::FRAC_PI_2;
            Projectile {
                from: wp(0.0, 0.0, 0.0),
                velocity: Vec3::new(a.sin(), 0.0, -a.cos()) * 900.0,
                radius: if i % 2 == 0 { 0.0 } else { 0.02 },
                dt: 1.0 / 60.0,
            }
        })
        .collect();
    let rays: Vec<Ray> = batch
        .iter()
        .map(|p| Ray::new(p.from, p.velocity.normalize_or_zero(), 100.0))
        .collect();
    // The jobs one batch spawns: one per bucket of the world's batch size.
    let chunks = COUNT.div_ceil(PhysicsWorldDesc::default().batch_ray_bucket as usize) as u64;
    for workers in [0, 3] {
        let jobs = JobSystem::new(workers);
        // Room for one batch's jobs and its one scope, and every worker started (KERN-31).
        jobs.reserve(euc_kernel::Reservation {
            queue_depth: chunks as usize,
            scope_states: 1,
        });
        let filter = QueryFilter::default();
        let mut out = Vec::with_capacity(COUNT);
        let mut hits = vec![None; COUNT];
        for _ in 0..2 {
            q.sweep_projectiles_on(&jobs, &batch, &filter, &mut out);
            q.batch_raycast(&jobs, &rays, &filter, &mut hits);
        }
        let before = allocations();
        q.sweep_projectiles_on(&jobs, &batch, &filter, &mut out);
        let sweeps = allocations() - before;
        let before = allocations();
        q.batch_raycast(&jobs, &rays, &filter, &mut hits);
        let casts = allocations() - before;
        println!(
            "{workers} workers: a warm sweep batch allocates {sweeps}, a warm ray batch \
             {casts}, for {chunks} jobs each"
        );
        assert!(out.iter().any(Option::is_some) && hits.iter().any(Option::is_some));
        assert_eq!(
            sweeps, 0,
            "{workers} workers: {sweeps} allocations for {chunks} jobs"
        );
        assert_eq!(
            casts, 0,
            "{workers} workers: {casts} allocations for {chunks} jobs"
        );
    }
}
