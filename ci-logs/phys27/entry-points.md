# PHYS-27: C8's projectile rows with the exact ball sweep

`cargo test -p euc_physics --test entry_points -- --ignored --nocapture entry_point_table`, working tree on main d82d9b5, then the same under `EUC_PHYSICS_BEFORE=phys27` (parry's cast).

## With PHYS-27

Projectile sweeps: 3 yaws, 5 angles (1°, 5°, 30°, 60°, 90° off the face).

| Projectile sweep | Start gaps | Cases | Missed | Worst stop short of the face (m) | Worst past the face (m) | Worst normal error (°) |
|---|---|---|---|---|---|---|
| cuboid wall, ball r = 0.02 m | 0.01 to 1 m | 45 | 0 | 2.93e-7 | 3.70e-6 | 0.020 |
| convex hull (box) wall, 20 m, ball r = 0.02 m | 0.01 to 1 m | 39 | 0 | 5.96e-8 | 2.09e-7 | 0.020 |
| trimesh wall, ball r = 0.02 m | 0.01 to 1 m | 45 | 0 | 2.93e-7 | 3.70e-6 | 0.020 |
| height-field floor, ball r = 0.02 m | 0.01 to 1 m | 45 | 0 | 1.19e-7 | 1.38e-7 | 0.000 |
| cuboid wall, ball r = 0.05 m | 0.01 to 1 m | 45 | 0 | 2.93e-7 | 3.70e-6 | 0.020 |
| convex hull (box) wall, 20 m, ball r = 0.05 m | 0.01 to 1 m | 39 | 0 | 5.96e-8 | 2.00e-7 | 0.020 |
| trimesh wall, ball r = 0.05 m | 0.01 to 1 m | 45 | 0 | 2.93e-7 | 3.70e-6 | 0.020 |
| height-field floor, ball r = 0.05 m | 0.01 to 1 m | 45 | 0 | 1.19e-7 | 1.38e-7 | 0.000 |
| cuboid wall, ball r = 0.2 m | 0.01 to 1 m | 45 | 0 | 3.59e-7 | 3.70e-6 | 0.020 |
| convex hull (box) wall, 20 m, ball r = 0.2 m | 0.01 to 1 m | 39 | 0 | 5.96e-8 | 2.09e-7 | 0.020 |
| trimesh wall, ball r = 0.2 m | 0.01 to 1 m | 45 | 0 | 3.59e-7 | 3.77e-6 | 0.020 |
| height-field floor, ball r = 0.2 m | 0.01 to 1 m | 45 | 0 | 5.96e-8 | 2.21e-7 | 0.000 |
| cuboid wall, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 1.14e-8 | 1.59e-8 | 0.020 |
| convex hull (box) wall, 20 m, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 1.14e-8 | 1.59e-8 | 0.020 |
| trimesh wall, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 6.21e-9 | 1.94e-8 | 0.020 |
| height-field floor, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 8.84e-10 | 5.75e-10 | 0.000 |
| cuboid wall, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 0 | 2.43e-8 | 2.10e-8 | 0.020 |
| convex hull (box) wall, 20 m, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 0 | 2.43e-8 | 2.10e-8 | 0.020 |
| trimesh wall, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 0 | 4.44e-9 | 1.99e-8 | 0.020 |
| height-field floor, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 0 | 1.73e-9 | 1.71e-9 | 0.000 |
| cuboid wall, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 2.35e-8 | 2.44e-8 | 0.020 |
| convex hull (box) wall, 20 m, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 2.35e-8 | 2.44e-8 | 0.020 |
| trimesh wall, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 6.46e-9 | 1.96e-8 | 0.020 |
| height-field floor, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 6.46e-9 | 4.22e-9 | 0.000 |

Projectile sweeps by angle, every shape, radius and yaw, from 0.01 to 1 m:

| Angle off the face | Worst stop short (m) | Worst past (m) |
|---|---|---|
| 1° | 3.59e-7 | 3.77e-6 |
| 5° | 1.11e-7 | 2.21e-7 |
| 30° | 1.19e-7 | 1.19e-7 |
| 60° | 2.31e-8 | 8.53e-8 |
| 90° | 5.96e-8 | 3.13e-8 |

## Under phys27 (parry's shape cast, as main had it)

Projectile sweeps: 3 yaws, 5 angles (1°, 5°, 30°, 60°, 90° off the face).

| Projectile sweep | Start gaps | Cases | Missed | Worst stop short of the face (m) | Worst past the face (m) | Worst normal error (°) |
|---|---|---|---|---|---|---|
| cuboid wall, ball r = 0.02 m | 0.01 to 1 m | 45 | 0 | 1.50e-2 | 8.11e-4 | 0.141 |
| convex hull (box) wall, 20 m, ball r = 0.02 m | 0.01 to 1 m | 39 | 0 | 1.58e-3 | 3.58e-6 | 0.020 |
| trimesh wall, ball r = 0.02 m | 0.01 to 1 m | 45 | 0 | 1.35e-2 | 1.22e-3 | 7.672 |
| height-field floor, ball r = 0.02 m | 0.01 to 1 m | 45 | 0 | 6.68e-4 | 2.47e-6 | 0.000 |
| cuboid wall, ball r = 0.05 m | 0.01 to 1 m | 45 | 0 | 1.23e-2 | 2.48e-3 | 0.354 |
| convex hull (box) wall, 20 m, ball r = 0.05 m | 0.01 to 1 m | 39 | 0 | 8.93e-4 | 1.31e-5 | 0.020 |
| trimesh wall, ball r = 0.05 m | 0.01 to 1 m | 45 | 0 | 1.06e-2 | 2.48e-3 | 24.121 |
| height-field floor, ball r = 0.05 m | 0.01 to 1 m | 45 | 0 | 3.50e-3 | 2.38e-8 | 0.056 |
| cuboid wall, ball r = 0.2 m | 0.01 to 1 m | 45 | 0 | 1.00e-2 | 8.45e-4 | 0.155 |
| convex hull (box) wall, 20 m, ball r = 0.2 m | 0.01 to 1 m | 39 | 0 | 9.49e-4 | 2.46e-5 | 0.020 |
| trimesh wall, ball r = 0.2 m | 0.01 to 1 m | 45 | 0 | 1.54e-2 | 3.42e-5 | 30.725 |
| height-field floor, ball r = 0.2 m | 0.01 to 1 m | 45 | 0 | 1.78e-3 | 5.48e-8 | 0.197 |
| cuboid wall, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 2 | 1.00e-3 | 9.97e-3 | 5.913 |
| convex hull (box) wall, 20 m, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 1.68e-3 | 1.29e-3 | 0.874 |
| trimesh wall, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 1.90e-3 | 1.00e-2 | 62.387 |
| height-field floor, ball r = 0.02 m | 1e-4 to 2e-3 m | 75 | 0 | 1.77e-4 | 1.97e-9 | 2.184 |
| cuboid wall, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 1 | 1.27e-3 | 3.58e-3 | 4.351 |
| convex hull (box) wall, 20 m, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 0 | 7.43e-4 | 2.96e-5 | 0.730 |
| trimesh wall, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 1 | 1.77e-3 | 5.42e-3 | 45.279 |
| height-field floor, ball r = 0.05 m | 1e-4 to 2e-3 m | 75 | 0 | 1.38e-4 | 5.77e-9 | 1.254 |
| cuboid wall, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 1 | 2.00e-3 | 1.00e-2 | 3.666 |
| convex hull (box) wall, 20 m, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 9.72e-4 | 1.38e-4 | 0.883 |
| trimesh wall, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 1.86e-3 | 1.21e-3 | 34.305 |
| height-field floor, ball r = 0.2 m | 1e-4 to 2e-3 m | 75 | 0 | 3.52e-4 | 3.01e-7 | 2.779 |

Projectile sweeps by angle, every shape, radius and yaw, from 0.01 to 1 m:

| Angle off the face | Worst stop short (m) | Worst past (m) |
|---|---|---|
| 1° | 1.50e-2 | 9.01e-4 |
| 5° | 1.54e-2 | 2.47e-6 |
| 30° | 1.37e-2 | 2.19e-3 |
| 60° | 1.18e-2 | 2.48e-3 |
| 90° | 1.34e-2 | 3.60e-5 |

