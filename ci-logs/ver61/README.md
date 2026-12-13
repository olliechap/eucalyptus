# VER-61: five runs of the nightly "net soak web" step

The step as `engine/ci/nightly.ron` has it, run as its own command from `engine/`:
`cargo run -p xtask -- soak net --transport udp --clients 3 --web-clients 1 --minutes 3 --seed 1`.

- Where: one Claude Code cloud container, 4 cores, Linux, Playwright's Chromium (headless), wasm-bindgen-cli 0.2.130.
- When: 2026-12-13, 21:03 (run 1's cold build) to 21:33 UTC, one after another with a minute between them. No scheduled
  nightly runs `ci/nightly.ron` yet, so these are agent runs of the step, as VER-48's note allows.
- Tree: main at `178b609e0` (tree `eed383fe2`), clean. Each log's first lines stamp HEAD, tree and host load.
- Every run exited 0 and passed; none was inconclusive (host probe not overloaded), so all five count.
- Redaction: the soak itself prints the sign-in fragment in the browser's console lines as `<sign-in token>`; the logs are otherwise as printed.
- Pace: `timer` in every run, the soak's default (VER-56 has not changed it).

Added loss is (declared lost minus conditioner drops) over sent, each way. A margin is the bound
(native clients' largest plus the slack) minus the browser's value; positive is inside the bound.
Client 2 is the browser.

#### run1-178b609e0: exit 0, passed True, inconclusive None, pace `timer`, HEAD `178b609e0`, tree `eed383fe2`, host overloaded False

| Client | RTT p50 ms | RTT p95 ms | Added loss up % (sent, lost, cond.) | Added loss down % (sent, lost, cond.) |
|---|---|---|---|---|
| 0 | 120.0 | 123.0 | 0.000 (10787, 107, 107) | -0.009 (10806, 116, 117) |
| 1 | 124.0 | 127.5 | 0.000 (10780, 113, 113) | 0.000 (10806, 101, 101) |
| 2 (browser) | 119.9 | 122.4 | 0.000 (10787, 105, 105) | -0.009 (10806, 114, 115) |

Browser margin at the judged bounds (bound minus browser; positive is inside): p50 margin 21.1 ms (slack 17), p95 margin 39.1 ms (slack 34), loss up margin 0.500 pp (slack 0.5), loss down margin 0.509 pp (slack 0.5). Browser p50 minus native largest: -4.1 ms; p95: -5.1 ms; loss up +0.000 pp, down -0.009 pp.

#### run2-178b609e0: exit 0, passed True, inconclusive None, pace `timer`, HEAD `178b609e0`, tree `eed383fe2`, host overloaded False

| Client | RTT p50 ms | RTT p95 ms | Added loss up % (sent, lost, cond.) | Added loss down % (sent, lost, cond.) |
|---|---|---|---|---|
| 0 | 121.8 | 129.3 | 0.000 (10756, 105, 105) | 0.000 (10806, 116, 116) |
| 1 | 122.8 | 126.1 | 0.000 (10739, 113, 113) | 0.000 (10806, 101, 101) |
| 2 (browser) | 125.6 | 127.6 | 0.000 (10783, 105, 105) | -0.009 (10806, 114, 115) |

Browser margin at the judged bounds (bound minus browser; positive is inside): p50 margin 14.2 ms (slack 17), p95 margin 35.7 ms (slack 34), loss up margin 0.500 pp (slack 0.5), loss down margin 0.509 pp (slack 0.5). Browser p50 minus native largest: +2.8 ms; p95: -1.7 ms; loss up +0.000 pp, down -0.009 pp.

#### run3-178b609e0: exit 0, passed True, inconclusive None, pace `timer`, HEAD `178b609e0`, tree `eed383fe2`, host overloaded False

| Client | RTT p50 ms | RTT p95 ms | Added loss up % (sent, lost, cond.) | Added loss down % (sent, lost, cond.) |
|---|---|---|---|---|
| 0 | 120.0 | 123.3 | 0.000 (10746, 105, 105) | 0.000 (10805, 116, 116) |
| 1 | 126.0 | 129.3 | 0.000 (10759, 113, 113) | 0.000 (10805, 101, 101) |
| 2 (browser) | 125.6 | 128.4 | 0.000 (10777, 105, 105) | -0.009 (10805, 114, 115) |

Browser margin at the judged bounds (bound minus browser; positive is inside): p50 margin 17.4 ms (slack 17), p95 margin 34.9 ms (slack 34), loss up margin 0.500 pp (slack 0.5), loss down margin 0.509 pp (slack 0.5). Browser p50 minus native largest: -0.4 ms; p95: -0.9 ms; loss up +0.000 pp, down -0.009 pp.

#### run4-178b609e0: exit 0, passed True, inconclusive None, pace `timer`, HEAD `178b609e0`, tree `eed383fe2`, host overloaded False

| Client | RTT p50 ms | RTT p95 ms | Added loss up % (sent, lost, cond.) | Added loss down % (sent, lost, cond.) |
|---|---|---|---|---|
| 0 | 128.3 | 132.2 | 0.000 (10738, 105, 105) | 0.000 (10801, 116, 116) |
| 1 | 125.4 | 129.2 | 0.000 (10684, 113, 113) | 0.000 (10801, 101, 101) |
| 2 (browser) | 120.7 | 123.1 | 0.000 (10786, 105, 105) | 0.000 (10801, 114, 114) |

Browser margin at the judged bounds (bound minus browser; positive is inside): p50 margin 24.6 ms (slack 17), p95 margin 43.1 ms (slack 34), loss up margin 0.500 pp (slack 0.5), loss down margin 0.500 pp (slack 0.5). Browser p50 minus native largest: -7.6 ms; p95: -9.1 ms; loss up +0.000 pp, down +0.000 pp.

#### run5-178b609e0: exit 0, passed True, inconclusive None, pace `timer`, HEAD `178b609e0`, tree `eed383fe2`, host overloaded False

| Client | RTT p50 ms | RTT p95 ms | Added loss up % (sent, lost, cond.) | Added loss down % (sent, lost, cond.) |
|---|---|---|---|---|
| 0 | 125.5 | 129.3 | 0.000 (10741, 105, 105) | 0.000 (10802, 116, 116) |
| 1 | 130.9 | 134.8 | 0.000 (10703, 113, 113) | 0.000 (10802, 101, 101) |
| 2 (browser) | 121.8 | 124.5 | 0.000 (10789, 105, 105) | -0.009 (10802, 114, 115) |

Browser margin at the judged bounds (bound minus browser; positive is inside): p50 margin 26.1 ms (slack 17), p95 margin 44.3 ms (slack 34), loss up margin 0.500 pp (slack 0.5), loss down margin 0.509 pp (slack 0.5). Browser p50 minus native largest: -9.1 ms; p95: -10.3 ms; loss up +0.000 pp, down -0.009 pp.

## Worst counted run on each bound

| Bound | Slack | Browser over native largest, worst run | Least margin |
|---|---|---|---|
| `browser_rtt_p50_slack_ms` | 17 ms | +2.8 ms (run 2) | 14.2 ms |
| `browser_rtt_p95_slack_ms` | 34 ms | -0.9 ms (run 3) | 34.9 ms |
| `browser_loss_slack_pct` | 0.5 pp | +0.000 pp up, +0.000 pp down (run 4) | 0.500 pp |

## Ruling

qa-lead (delegated, Decision Maker, 2026-12-13), `reviews/ver61-bounds-ruling.md`: the round-trip
slacks are confirmed at 17 and 34 ms; the loss slack moves from 0.5 to 0.1 points. All five runs
pass at 0.1 (least margin 0.1 pp up, 0.109 pp down). VER-66 reads them again on a scheduled nightly host.
