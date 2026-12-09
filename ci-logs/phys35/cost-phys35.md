# PHYS-35: phys25_cost, phys35

`EUC_PHYSICS_BEFORE=phys35 cargo test --release -p euc_physics --test phys25_cost -- --ignored --nocapture --test-threads 1` (5 runs, the controllers interleaved) at 24c879e on a 4-vCPU cloud container. Dense floors and row M are under R84(4)'s Stress bar in both arms. The six failures in both arms are main's: PHYS-39's named exceptions (the crowds and stairs at 1,000 m) and R170(1)'s valve uses at 0 m.

```
test phys25_cost ... load average at the start: 0.96 1.68 2.05 2/163 18197
| scene | offset (m) | controller | mean µs | p99 µs | worst µs | part-queries or casts per pawn-tick | worst 15-tick replay, pawn 0 (ms) | replay against today's | bar | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| open field | 0 | today | 4.67 | 6.85 | 31.80 | 4.00 | 0.099 |  |  |  |
| open field | 0 | mover | 5.79 | 10.25 | 38.92 | 3.00 | 0.126 | 1.27× | mean ≤ 8 µs; queries ≤ today's 4.00; replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, open field at 0 m: mean 1.19–1.26×, p99 1.07–1.54×, replay 0.97–1.99×
| wall | 0 | today | 6.89 | 8.98 | 43.35 | 6.99 | 0.162 |  |  |  |
| wall | 0 | mover | 8.49 | 13.94 | 33.38 | 5.00 | 0.154 | 0.95× | mean ≤ 15 µs (8 µs target: not met); replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, wall at 0 m: mean 1.09–1.37×, p99 0.66–2.62×, replay 0.83–1.37×
| 90° corner | 0 | today | 11.11 | 25.34 | 34.19 | 8.72 | 0.202 |  |  |  |
| 90° corner | 0 | mover | 13.52 | 29.82 | 84.10 | 8.66 | 0.278 | 1.38× | mean 1.22× and p99 1.18× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 90° corner at 0 m: mean 0.93–1.23×, p99 0.77–1.21×, replay 0.22–2.06×
| crease | 0 | today | 5.79 | 11.14 | 27.59 | 3.81 | 0.132 |  |  |  |
| crease | 0 | mover | 6.15 | 10.36 | 26.04 | 4.11 | 0.125 | 0.95× | mean 1.06× and p99 0.93× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, crease at 0 m: mean 1.06–1.07×, p99 0.78–0.96×, replay 0.87–0.99×
| stairs | 0 | today | 6.27 | 13.31 | 29.52 | 5.88 | 0.186 |  |  |  |
| stairs | 0 | mover | 7.96 | 20.47 | 36.60 | 6.14 | 0.272 | 1.46× | mean 1.27× and p99 1.54× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, stairs at 0 m: mean 1.25–1.33×, p99 1.29–1.55×, replay 1.27–2.05×
| 2 m trimesh | 0 | today | 12.30 | 28.61 | 62.94 | 4.00 | 0.254 |  |  |  |
| 2 m trimesh | 0 | mover | 10.95 | 25.74 | 39.41 | 10.40 | 0.217 | 0.86× | mean 0.89× and p99 0.90× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 2 m trimesh at 0 m: mean 0.83–0.90×, p99 0.47–1.01×, replay 0.82–1.10×
| dense 0.25 m mesh | 0 | today | 158.74 | 215.33 | 378.45 | 4.00 | 2.697 |  |  |  |
| dense 0.25 m mesh | 0 | mover | 141.96 | 184.03 | 606.55 | 171.69 | 3.091 | 1.15× | mean 0.89× and p99 0.85× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.25 m mesh at 0 m: mean 0.82–0.90×, p99 0.44–1.43×, replay 0.47–1.57×
| dense 0.1 m mesh | 0 | today | 657.27 | 829.16 | 1193.62 | 4.00 | 11.907 |  |  |  |
| dense 0.1 m mesh | 0 | mover | 828.92 | 955.70 | 2311.19 | 771.72 | 14.480 | 1.22× | mean 1.26× and p99 1.15× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.1 m mesh at 0 m: mean 1.26–1.28×, p99 1.01–1.50×, replay 1.07–1.31×
| height field 0.25 m | 0 | today | 169.70 | 206.43 | 286.82 | 4.00 | 2.780 |  |  |  |
| height field 0.25 m | 0 | mover | 144.19 | 173.43 | 197.78 | 171.72 | 2.326 | 0.84× | mean 0.85× and p99 0.84× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.25 m at 0 m: mean 0.84–0.86×, p99 0.82–0.90×, replay 0.77–1.16×
| height field 0.1 m | 0 | today | 732.13 | 789.13 | 850.62 | 4.00 | 11.344 |  |  |  |
| height field 0.1 m | 0 | mover | 844.99 | 960.66 | 1114.14 | 771.89 | 13.307 | 1.17× | mean 1.15× and p99 1.22× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.1 m at 0 m: mean 1.12–1.18×, p99 1.19–1.41×, replay 1.14–1.45×
| crowd of 16 | 0 | today | 6.84 | 17.04 | 29.92 | 7.61 | 0.187 |  |  |  |
| crowd of 16 | 0 | mover | 15.48 | 35.80 | 47.10 | 10.99 | 0.264 | 1.41× | mean 2.26× and p99 2.10× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | FAIL |
ratio per run, crowd of 16 at 0 m: mean 2.23–2.31×, p99 1.77–2.92×, replay 1.32–1.76×
| crowd of 150 | 0 | today | 5.92 | 13.66 | 40.41 | 5.95 | 0.198 |  |  |  |
| crowd of 150 | 0 | mover | 10.02 | 31.19 | 60.31 | 6.67 | 0.312 | 1.58× | mean 1.69× and p99 2.28× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | FAIL |
ratio per run, crowd of 150 at 0 m: mean 1.69–1.70×, p99 2.19–2.35×, replay 1.46–1.74×
| open field | 1000 | today | 3.63 | 4.55 | 25.23 | 4.00 | 0.079 |  |  |  |
| open field | 1000 | mover | 4.22 | 5.60 | 22.21 | 3.00 | 0.081 | 1.02× | mean ≤ 8 µs; queries ≤ today's 4.00; replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, open field at 1000 m: mean 1.16–1.17×, p99 1.13–1.40×, replay 1.01–1.76×
| wall | 1000 | today | 6.81 | 8.85 | 29.13 | 6.99 | 0.128 |  |  |  |
| wall | 1000 | mover | 8.99 | 21.28 | 32.98 | 5.99 | 0.158 | 1.24× | mean ≤ 15 µs (8 µs target: not met); replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, wall at 1000 m: mean 1.28–1.33×, p99 1.02–2.56×, replay 1.16–1.29×
| 90° corner | 1000 | today | 10.10 | 22.99 | 36.34 | 8.72 | 0.187 |  |  |  |
| 90° corner | 1000 | mover | 14.22 | 29.04 | 44.35 | 10.55 | 0.252 | 1.35× | mean 1.41× and p99 1.26× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 90° corner at 1000 m: mean 1.38–1.42×, p99 1.17–1.31×, replay 1.34–1.42×
| crease | 1000 | today | 5.63 | 12.22 | 31.21 | 3.81 | 0.134 |  |  |  |
| crease | 1000 | mover | 6.99 | 10.91 | 29.13 | 4.91 | 0.132 | 0.99× | mean 1.24× and p99 0.89× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, crease at 1000 m: mean 1.23–1.24×, p99 0.88–1.09×, replay 0.96–1.01×
| stairs | 1000 | today | 5.97 | 10.93 | 33.00 | 5.88 | 0.167 |  |  |  |
| stairs | 1000 | mover | 13.02 | 51.01 | 69.03 | 8.02 | 0.603 | 3.61× | mean 2.18× and p99 4.67× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | FAIL |
ratio per run, stairs at 1000 m: mean 2.13–2.24×, p99 3.93–4.78×, replay 3.47–4.05×
| 2 m trimesh | 1000 | today | 12.40 | 27.47 | 40.75 | 4.00 | 0.250 |  |  |  |
| 2 m trimesh | 1000 | mover | 10.85 | 23.44 | 39.98 | 10.40 | 0.216 | 0.86× | mean 0.88× and p99 0.85× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 2 m trimesh at 1000 m: mean 0.87–0.88×, p99 0.70–1.01×, replay 0.79–0.89×
| dense 0.25 m mesh | 1000 | today | 160.94 | 213.62 | 384.25 | 4.00 | 2.978 |  |  |  |
| dense 0.25 m mesh | 1000 | mover | 142.28 | 178.06 | 372.12 | 171.68 | 2.760 | 0.93× | mean 0.88× and p99 0.83× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.25 m mesh at 1000 m: mean 0.85–0.90×, p99 0.81–1.26×, replay 0.59–1.02×
| dense 0.1 m mesh | 1000 | today | 656.61 | 834.22 | 2404.43 | 4.00 | 12.490 |  |  |  |
| dense 0.1 m mesh | 1000 | mover | 829.47 | 956.26 | 2274.21 | 771.59 | 14.169 | 1.13× | mean 1.26× and p99 1.15× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.1 m mesh at 1000 m: mean 1.26–1.28×, p99 1.02–1.54×, replay 1.09–1.48×
| height field 0.25 m | 1000 | today | 169.55 | 210.18 | 271.75 | 4.00 | 2.779 |  |  |  |
| height field 0.25 m | 1000 | mover | 144.15 | 174.62 | 243.42 | 171.69 | 2.371 | 0.85× | mean 0.85× and p99 0.83× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.25 m at 1000 m: mean 0.85–0.88×, p99 0.82–0.89×, replay 0.82–1.21×
| height field 0.1 m | 1000 | today | 733.62 | 786.17 | 893.29 | 4.00 | 11.300 |  |  |  |
| height field 0.1 m | 1000 | mover | 847.55 | 962.86 | 1098.48 | 771.74 | 13.285 | 1.18× | mean 1.16× and p99 1.22× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.1 m at 1000 m: mean 1.15–1.22×, p99 1.15–3.51×, replay 1.02–1.89×
| crowd of 16 | 1000 | today | 6.67 | 13.26 | 31.30 | 7.64 | 0.168 |  |  |  |
| crowd of 16 | 1000 | mover | 17.11 | 40.66 | 57.58 | 12.84 | 0.363 | 2.16× | mean 2.56× and p99 3.07× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | FAIL |
ratio per run, crowd of 16 at 1000 m: mean 2.45–2.58×, p99 2.24–3.20×, replay 2.07–2.42×
| crowd of 150 | 1000 | today | 5.93 | 15.67 | 229.07 | 5.96 | 0.207 |  |  |  |
| crowd of 150 | 1000 | mover | 10.86 | 31.66 | 108.49 | 7.32 | 0.437 | 2.11× | mean 1.83× and p99 2.02× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | FAIL |
ratio per run, crowd of 150 at 1000 m: mean 1.72–1.91×, p99 1.97–2.21×, replay 2.04–2.30×
| open field | 1088 | today | 3.64 | 4.63 | 21.55 | 4.00 | 0.074 |  |  |  |
| open field | 1088 | mover | 4.20 | 5.19 | 24.51 | 3.00 | 0.083 | 1.13× | reported (R84(7)); replay ≤ 2× today's | pass |
ratio per run, open field at 1088 m: mean 1.13–1.19×, p99 0.85–1.36×, replay 0.91–1.83×
| wall | 1088 | today | 6.82 | 8.73 | 29.73 | 6.99 | 0.133 |  |  |  |
| wall | 1088 | mover | 8.98 | 20.95 | 31.24 | 5.99 | 0.163 | 1.22× | reported (R84(7)); replay ≤ 2× today's | pass |
ratio per run, wall at 1088 m: mean 1.30–1.34×, p99 1.78–2.57×, replay 1.04–1.71×
| crowd of 16, all axes | 1000 | today | 6.61 | 12.00 | 30.13 | 7.56 | 0.174 |  |  |  |
| crowd of 16, all axes | 1000 | mover | 19.09 | 43.07 | 59.05 | 13.85 | 0.403 | 2.31× | reported (R84(7)); replay ≤ 2× today's | FAIL |
ratio per run, crowd of 16, all axes at 1000 m: mean 2.81–2.97×, p99 2.37–3.67×, replay 2.22–2.36×
| row M trimesh | 1088 | today | 21.93 | 53.97 | 70.85 | 4.00 | 0.598 |  |  |  |
| row M trimesh | 1088 | mover | 21.82 | 45.93 | 60.62 | 19.80 | 0.560 | 0.94× | mean 1.00× and p99 0.85× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, row M trimesh at 1088 m: mean 0.96–1.36×, p99 0.73–1.04×, replay 0.89–5.71×
| row M height field | 1088 | today | 21.96 | 54.22 | 73.08 | 4.00 | 0.613 |  |  |  |
| row M height field | 1088 | mover | 21.89 | 48.44 | 68.79 | 19.50 | 0.586 | 0.95× | mean 1.00× and p99 0.89× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, row M height field at 1088 m: mean 0.99–1.00×, p99 0.79–0.92×, replay 0.93–0.97×

R84 bars failed: 6
  FAIL crowd of 16 at 0 m
  FAIL crowd of 150 at 0 m
  FAIL stairs at 1000 m
  FAIL crowd of 16 at 1000 m
  FAIL crowd of 150 at 1000 m
  FAIL crowd of 16, all axes at 1000 m

FAILED

failures:

failures:
    phys25_cost

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 29.51s

error: test failed, to rerun pass `-p euc_physics --test phys25_cost`
```
