# PHYS-35: phys25_cost, head

`cargo test --release -p euc_physics --test phys25_cost -- --ignored --nocapture --test-threads 1` (5 runs, the controllers interleaved) at 24c879e on a 4-vCPU cloud container. Dense floors and row M are under R84(4)'s Stress bar in both arms. The six failures in both arms are main's: PHYS-39's named exceptions (the crowds and stairs at 1,000 m) and R170(1)'s valve uses at 0 m.

```
test phys25_cost ... load average at the start: 0.94 1.73 2.07 2/163 18184
| scene | offset (m) | controller | mean µs | p99 µs | worst µs | part-queries or casts per pawn-tick | worst 15-tick replay, pawn 0 (ms) | replay against today's | bar | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| open field | 0 | today | 3.69 | 4.50 | 29.82 | 4.00 | 0.082 |  |  |  |
| open field | 0 | mover | 4.44 | 6.00 | 31.47 | 3.00 | 0.094 | 1.15× | mean ≤ 8 µs; queries ≤ today's 4.00; replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, open field at 0 m: mean 1.15–1.59×, p99 1.01–1.58×, replay 0.74–4.31×
| wall | 0 | today | 7.04 | 19.77 | 127.05 | 6.99 | 0.236 |  |  |  |
| wall | 0 | mover | 9.10 | 23.15 | 65.92 | 5.00 | 0.199 | 0.84× | mean ≤ 15 µs (8 µs target: not met); replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, wall at 0 m: mean 0.79–1.34×, p99 1.12–2.88×, replay 0.07–1.30×
| 90° corner | 0 | today | 11.11 | 25.48 | 39.81 | 8.72 | 0.206 |  |  |  |
| 90° corner | 0 | mover | 14.46 | 30.65 | 48.92 | 8.66 | 0.260 | 1.26× | mean 1.30× and p99 1.20× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 90° corner at 0 m: mean 1.29–1.32×, p99 1.15–1.27×, replay 1.07–1.62×
| crease | 0 | today | 5.89 | 12.35 | 51.69 | 3.81 | 0.149 |  |  |  |
| crease | 0 | mover | 6.31 | 10.82 | 26.27 | 4.11 | 0.126 | 0.85× | mean 1.07× and p99 0.88× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, crease at 0 m: mean 0.75–1.95×, p99 0.77–1.83×, replay 0.08–16.30×
| stairs | 0 | today | 6.27 | 15.09 | 26.93 | 5.88 | 0.179 |  |  |  |
| stairs | 0 | mover | 8.00 | 20.11 | 33.08 | 6.12 | 0.253 | 1.41× | mean 1.28× and p99 1.33× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, stairs at 0 m: mean 1.25–1.31×, p99 1.21–1.50×, replay 1.17–1.60×
| 2 m trimesh | 0 | today | 12.45 | 29.44 | 69.28 | 4.00 | 0.287 |  |  |  |
| 2 m trimesh | 0 | mover | 8.72 | 21.89 | 31.85 | 6.57 | 0.169 | 0.59× | mean 0.70× and p99 0.74× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 2 m trimesh at 0 m: mean 0.68–0.74×, p99 0.72–0.84×, replay 0.35–1.06×
| dense 0.25 m mesh | 0 | today | 161.04 | 249.48 | 628.20 | 4.00 | 2.973 |  |  |  |
| dense 0.25 m mesh | 0 | mover | 30.98 | 54.34 | 164.41 | 11.82 | 0.604 | 0.20× | mean 0.19× and p99 0.22× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.25 m mesh at 0 m: mean 0.18–0.20×, p99 0.17–0.26×, replay 0.08–0.37×
| dense 0.1 m mesh | 0 | today | 661.49 | 849.37 | 2583.29 | 4.00 | 14.763 |  |  |  |
| dense 0.1 m mesh | 0 | mover | 104.68 | 137.69 | 292.84 | 11.13 | 1.835 | 0.12× | mean 0.16× and p99 0.16× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.1 m mesh at 0 m: mean 0.14–0.16×, p99 0.08–0.18×, replay 0.11–0.16×
| height field 0.25 m | 0 | today | 170.18 | 207.04 | 274.17 | 4.00 | 2.703 |  |  |  |
| height field 0.25 m | 0 | mover | 36.35 | 54.87 | 63.50 | 11.83 | 0.594 | 0.22× | mean 0.21× and p99 0.26× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.25 m at 0 m: mean 0.21–0.21×, p99 0.23–0.26×, replay 0.14–0.23×
| height field 0.1 m | 0 | today | 772.96 | 1592.34 | 3315.16 | 4.00 | 15.209 |  |  |  |
| height field 0.1 m | 0 | mover | 132.08 | 162.72 | 308.64 | 11.11 | 2.175 | 0.14× | mean 0.17× and p99 0.10× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.1 m at 0 m: mean 0.15–0.18×, p99 0.02–0.20×, replay 0.10–0.19×
| crowd of 16 | 0 | today | 6.81 | 12.45 | 29.66 | 7.61 | 0.167 |  |  |  |
| crowd of 16 | 0 | mover | 15.10 | 37.81 | 47.83 | 9.51 | 0.275 | 1.65× | mean 2.22× and p99 3.04× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | FAIL |
ratio per run, crowd of 16 at 0 m: mean 1.05–2.24×, p99 1.37–3.21×, replay 1.37–1.86×
| crowd of 150 | 0 | today | 6.16 | 13.95 | 223.17 | 5.95 | 0.195 |  |  |  |
| crowd of 150 | 0 | mover | 10.10 | 28.72 | 276.71 | 6.19 | 0.330 | 1.69× | mean 1.64× and p99 2.06× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | FAIL |
ratio per run, crowd of 150 at 0 m: mean 1.56–1.91×, p99 1.95–2.40×, replay 1.66–2.09×
| open field | 1000 | today | 3.66 | 4.47 | 22.22 | 4.00 | 0.092 |  |  |  |
| open field | 1000 | mover | 4.34 | 5.83 | 22.19 | 3.00 | 0.083 | 0.91× | mean ≤ 8 µs; queries ≤ today's 4.00; replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, open field at 1000 m: mean 1.11–1.20×, p99 0.38–1.33×, replay 0.66–1.21×
| wall | 1000 | today | 6.82 | 8.39 | 28.09 | 6.99 | 0.127 |  |  |  |
| wall | 1000 | mover | 9.55 | 22.35 | 33.43 | 5.99 | 0.174 | 1.38× | mean ≤ 15 µs (8 µs target: not met); replay ≤ 1 ms and ≤ 2× today's | pass |
ratio per run, wall at 1000 m: mean 0.85–1.45×, p99 1.09–2.82×, replay 0.06–3.15×
| 90° corner | 1000 | today | 10.27 | 23.48 | 98.03 | 8.72 | 0.245 |  |  |  |
| 90° corner | 1000 | mover | 15.77 | 32.42 | 120.84 | 10.55 | 0.366 | 1.49× | mean 1.54× and p99 1.38× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, 90° corner at 1000 m: mean 1.46–1.59×, p99 1.15–1.52×, replay 0.72–1.99×
| crease | 1000 | today | 5.77 | 12.61 | 31.06 | 3.81 | 0.155 |  |  |  |
| crease | 1000 | mover | 7.27 | 10.72 | 31.51 | 4.91 | 0.145 | 0.94× | mean 1.26× and p99 0.85× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, crease at 1000 m: mean 1.25–1.27×, p99 0.84–0.89×, replay 0.81–0.96×
| stairs | 1000 | today | 6.00 | 13.69 | 36.68 | 5.88 | 0.185 |  |  |  |
| stairs | 1000 | mover | 13.10 | 50.84 | 57.44 | 8.01 | 0.604 | 3.27× | mean 2.18× and p99 3.71× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | FAIL |
ratio per run, stairs at 1000 m: mean 1.44–2.26×, p99 2.52–4.80×, replay 0.43–3.61×
| 2 m trimesh | 1000 | today | 12.32 | 25.98 | 33.07 | 4.00 | 0.246 |  |  |  |
| 2 m trimesh | 1000 | mover | 8.86 | 19.84 | 29.11 | 6.82 | 0.168 | 0.68× | mean 0.72× and p99 0.76× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, 2 m trimesh at 1000 m: mean 0.71–0.72×, p99 0.58–0.91×, replay 0.65–0.72×
| dense 0.25 m mesh | 1000 | today | 160.27 | 210.63 | 225.39 | 4.00 | 2.714 |  |  |  |
| dense 0.25 m mesh | 1000 | mover | 35.23 | 58.03 | 88.49 | 17.88 | 0.669 | 0.25× | mean 0.22× and p99 0.28× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.25 m mesh at 1000 m: mean 0.22–0.22×, p99 0.27–0.29×, replay 0.24–0.26×
| dense 0.1 m mesh | 1000 | today | 669.00 | 973.96 | 2447.21 | 4.00 | 15.145 |  |  |  |
| dense 0.1 m mesh | 1000 | mover | 117.90 | 160.78 | 283.81 | 29.54 | 1.931 | 0.13× | mean 0.18× and p99 0.17× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, dense 0.1 m mesh at 1000 m: mean 0.17–0.18×, p99 0.06–0.20×, replay 0.10–0.18×
| height field 0.25 m | 1000 | today | 172.82 | 221.22 | 814.13 | 4.00 | 3.613 |  |  |  |
| height field 0.25 m | 1000 | mover | 41.36 | 66.59 | 98.52 | 17.90 | 0.764 | 0.21× | mean 0.24× and p99 0.30× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.25 m at 1000 m: mean 0.24–0.33×, p99 0.29–2.07×, replay 0.16–0.76×
| height field 0.1 m | 1000 | today | 737.64 | 803.74 | 1052.80 | 4.00 | 11.525 |  |  |  |
| height field 0.1 m | 1000 | mover | 145.04 | 174.07 | 225.12 | 29.57 | 2.302 | 0.20× | mean 0.20× and p99 0.22× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | pass |
ratio per run, height field 0.1 m at 1000 m: mean 0.20–0.20×, p99 0.21–0.22×, replay 0.20–0.21×
| crowd of 16 | 1000 | today | 6.67 | 16.16 | 30.76 | 7.64 | 0.173 |  |  |  |
| crowd of 16 | 1000 | mover | 16.88 | 38.87 | 54.57 | 11.39 | 0.382 | 2.21× | mean 2.53× and p99 2.41× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs not met | FAIL |
ratio per run, crowd of 16 at 1000 m: mean 2.51–2.54×, p99 2.17–2.98×, replay 2.14–2.29×
| crowd of 150 | 1000 | today | 6.00 | 16.09 | 133.06 | 5.96 | 0.193 |  |  |  |
| crowd of 150 | 1000 | mover | 11.50 | 31.71 | 1661.81 | 6.77 | 0.493 | 2.55× | mean 1.92× and p99 1.97× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | FAIL |
ratio per run, crowd of 150 at 1000 m: mean 1.79–1.96×, p99 1.79–2.16×, replay 2.19–2.80×
| open field | 1088 | today | 3.66 | 4.85 | 24.46 | 4.00 | 0.086 |  |  |  |
| open field | 1088 | mover | 4.56 | 6.30 | 24.95 | 3.00 | 0.108 | 1.26× | reported (R84(7)); replay ≤ 2× today's | pass |
ratio per run, open field at 1088 m: mean 1.07–1.27×, p99 0.36–3.38×, replay 0.68–2.01×
| wall | 1088 | today | 6.92 | 11.63 | 37.90 | 6.99 | 0.143 |  |  |  |
| wall | 1088 | mover | 9.55 | 24.67 | 35.13 | 5.99 | 0.168 | 1.18× | reported (R84(7)); replay ≤ 2× today's | pass |
ratio per run, wall at 1088 m: mean 1.37–1.43×, p99 1.12–2.79×, replay 0.93–3.11×
| crowd of 16, all axes | 1000 | today | 6.88 | 20.46 | 149.16 | 7.56 | 0.174 |  |  |  |
| crowd of 16, all axes | 1000 | mover | 19.35 | 45.24 | 245.92 | 12.41 | 0.440 | 2.53× | reported (R84(7)); replay ≤ 2× today's | FAIL |
ratio per run, crowd of 16, all axes at 1000 m: mean 2.47–3.04×, p99 1.78–3.78×, replay 2.33–2.66×
| row M trimesh | 1088 | today | 22.09 | 53.31 | 100.83 | 4.00 | 0.606 |  |  |  |
| row M trimesh | 1088 | mover | 12.71 | 29.15 | 38.12 | 7.87 | 0.261 | 0.43× | mean 0.58× and p99 0.55× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, row M trimesh at 1088 m: mean 0.39–0.58×, p99 0.44–0.58×, replay 0.08–0.44×
| row M height field | 1088 | today | 21.90 | 54.33 | 66.27 | 4.00 | 0.605 |  |  |  |
| row M height field | 1088 | mover | 13.28 | 28.14 | 38.84 | 7.40 | 0.297 | 0.49× | mean 0.61× and p99 0.52× today's, each ≤ 2× (valve 3×, R84(8)); replay ≤ 2×; 15 µs met | pass |
ratio per run, row M height field at 1088 m: mean 0.61–0.61×, p99 0.51–0.55×, replay 0.46–0.50×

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

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 20.12s

error: test failed, to rerun pass `-p euc_physics --test phys25_cost`
```
