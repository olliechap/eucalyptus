# PHYS-27: bench_projectile_sweeps with and without the exact ball sweep

`cargo test --release -p euc_physics --test projectiles bench_projectile_sweeps -- --ignored --nocapture --test-threads 1`, at 24c879e (main d82d9b5 plus this change), on a 4-vCPU cloud container, load under 1 at the start; `EUC_PHYSICS_BEFORE=phys27` (parry's cast, as main) and the head interleaved three times. City scene, 2,000 rounds, half points and half 2 cm balls; the jobs figure is `sweep_projectiles_on` with 3 workers.

```
run 1, EUC_PHYSICS_BEFORE=phys27: test bench_projectile_sweeps ... serial batch: median 1.6484 ms; 1578 of 2000 hit; 3 workers euc_physics::bench_projectile_sweeps: median 0.7042 ms over 15 samples 
run 1, EUC_PHYSICS_BEFORE=(none): test bench_projectile_sweeps ... serial batch: median 1.2603 ms; 1578 of 2000 hit; 3 workers euc_physics::bench_projectile_sweeps: median 0.4619 ms over 15 samples 
run 2, EUC_PHYSICS_BEFORE=phys27: test bench_projectile_sweeps ... serial batch: median 1.6832 ms; 1578 of 2000 hit; 3 workers euc_physics::bench_projectile_sweeps: median 0.7769 ms over 15 samples 
run 2, EUC_PHYSICS_BEFORE=(none): test bench_projectile_sweeps ... serial batch: median 0.9063 ms; 1578 of 2000 hit; 3 workers euc_physics::bench_projectile_sweeps: median 0.5419 ms over 15 samples 
run 3, EUC_PHYSICS_BEFORE=phys27: test bench_projectile_sweeps ... serial batch: median 2.1776 ms; 1578 of 2000 hit; 3 workers euc_physics::bench_projectile_sweeps: median 0.7519 ms over 15 samples 
run 3, EUC_PHYSICS_BEFORE=(none): test bench_projectile_sweeps ... serial batch: median 0.9023 ms; 1578 of 2000 hit; 3 workers euc_physics::bench_projectile_sweeps: median 0.3921 ms over 15 samples 
```
