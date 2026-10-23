# Phase 6: sessions at scale

> **Archived.** This roadmap is superseded by the build plan, [`docs/game-engine/build/`](../../build/README.md),
> which sets the order of work. It is kept because module specs and the build plan cite its phase
> levels, budgets and gates (P1 to P7).

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-23 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Game | The P5 city with other people in it: drop-in sessions for races and co-op activities, chosen when the phase is built |
| Players | Drop-in co-op for small activities. The engine gate is a 150-participant session at 60 Hz, and 128 Hz sessions of 48 or fewer |
| Platforms | PC and consoles, cross-play |
| Engine goal | The P3 netcode, the P4 world and the P5 city, at session scale, operated live |
| Previous phase | [P5: a single-player open city](phase-5-open-city.md) |
| Next phase | [P7: a persistent online world](phase-7-persistent-online.md) |
| Overview | [Roadmap](README.md) |

## 1. What the phase game must be

The P6 game is the P5 city shared: you join, do one thing with other people, and leave. The
single-player city is still there when you leave. Which activities ship gets decided when the phase
is built. It has to exercise:

- **Activities from P4 and P5 with other players**: a race from an existing course, and a co-op
  activity of 10–15 minutes (a heist or a job) whose rules match the single-player version.
- **A session that holds other people elsewhere** in the same city, with interest management so a
  client replicates only who is relevant.
- **150 participants at 60 Hz** as the soak: players plus bots filling the city so replication v2,
  bandwidth and server tick are proven on a real map. The bots are not a mode.
- **128 Hz for sessions of 48 or fewer**: a race or a co-op activity is the small session.
- **Live content**: a weekly content turnover patched onto the live city with no downtime.
- **Civilians stay never a target** with other players present.

**Picture**: the same third-person cameras as P5. Other players are people on that camera, not a
new view.

## 2. Scope

**Out of scope**: persistent properties, server meshing, a second map, battle-royale rules.
Persistence is P7.

**Who makes it**: Almost nothing new is drawn; the city, the vehicles and the weapons are the P5
library. Agents generate the session UI, the weekly content, and any prop that content needs. A
person approves every live change. The [asset database](../../modules/assets/asset-database.md)
checks those additions like any other agent-made asset.
[Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) delivers the weekly
content. [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) ships the
turnover. [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) is where a regression
becomes a task. Live-ops agents work tasks from the
[agent orchestration](../../modules/ai-tooling/agent-orchestration.md) board.

## 3. Engine modules and maturity

Everything from P5 carries forward. New or hardened in P6:

| Module | Level | What P6 needs |
|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | ↑ | Server-mode scheduling tuned for 128 Hz; latency-critical lanes on clients |
| [World partition](../../modules/world/world-partition.md) | ↑ | Server-side spatial partition feeding interest management; data layers for the active activity and the race route |
| [Terrain and foliage](../../modules/world/terrain-foliage.md) | v2 | The world frame, with foliage LOD consistent across clients on a race |
| [Time and weather](../../modules/world/time-weather.md) | ↑ | Networked weather and time for the session |
| [Character rendering](../../modules/rendering/character-rendering.md) | ↑ | Other players at range, with a readable silhouette; the 150-participant LOD budget |
| [Physics](../../modules/simulation/physics.md) | ↑ | Server rewind for a full session within budget; batched hitscan |
| [Vehicles](../../modules/simulation/vehicles.md) | v2 | Networked vehicles and mounts at session scale; prediction for driver and passenger |
| [Destruction](../../modules/simulation/destruction.md) | v2 | Server-authoritative destruction log, deterministic replay, late-join catch-up |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | Voice playback, the race mix, footstep priority when the session is full |
| [Input](../../modules/gameplay/input.md) | v2 | Cross-play aim assist fairness, input-device telemetry |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | Voice rows, push-to-talk, session lock reasons, the allow-listed settings event on dashboards |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | ↑ | Session join and leave, race starts, co-op activity stages and seats, spectating a race |
| [Transport](../../modules/networking/transport.md) | v2 | Server socket scaling, congestion control under load, relay support |
| [Replication](../../modules/networking/replication.md) | v2 | Interest management and priority for 150 participants and the city's replicated entities, delta compression, per-client bandwidth budgets |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | v2 | 60/128 Hz tick, adaptive interpolation, bounded rewind, hit-claim validation throughput |
| [Anti-cheat](../../modules/networking/anti-cheat.md) | v2 | Statistical detection, client integrity plugin, replay review, enforcement |
| [Online services](../../modules/networking/online-services.md) | v2 | Fleet autoscaling, session finding, parties, cross-play identity, proximity voice, entitlements |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | ↑ | Weekly content and activity messages, delivered live |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | ↑ | Live-ops tasks for harness agents: telemetry triage, content proposals, hotfix preparation (human-approved) |
| [Verification](../../modules/ai-tooling/verification.md) | ↑ | 150-client bot soaks, server tick gates at 60/128 Hz, exploit-finding bots, cross-play tests |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | v2 | Live patches without downtime, weekly content, multi-platform submission |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | v2 | Real-time dashboards, remote config, regression auto-filing |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Session skeleton | Replication v2, server socket scaling, 150 bot clients in a greybox city | 150 bots at 60 Hz, server CPU ≤ 8 ms/tick, bandwidth inside budget |
| M2 Two-player slice | A race and a co-op activity with a second player, on the P5 city, destruction and vehicles included | §6 latency and hit-registration targets met; feel rating ≥ 4/5 |
| M3 Activities and the small tick | Every shipped activity, 128 Hz on sessions of 48 or fewer, voice, parties, cross-play | Closed beta across regions |
| M4 Live content | Anti-cheat v2, live patching, the weekly turnover, dashboards | A weekly turnover ships with no downtime |
| M5 Launch | Public sessions | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a network lead, a security lead, a live-ops director, and the designer who
owns the activities. One person approves each week's content.

**Agents**

- *Scale implementers* work on replication, transport and prediction v2 against the 150-bot soak. Every change reports server CPU, bandwidth and hit-disagreement.
- *Exploit-hunting bots* search the map for stuck spots, skips and item duplication.
- *Anti-cheat agents* evaluate detection on labelled replays. Enforcement stays with human analysts.
- *Live-ops agents* propose the next week's content as diffs. Humans approve every live change.
- *Backend agents* load-test the fleet and the session finder.

**Key practice**: every merge to networking, gameplay or world code is followed by a nightly soak of
a full session and of a two-player race, with hard gates on tick, bandwidth, hit agreement and the
civilian-safety rule.

**Example agent-sized tasks**

- "Add distance- and visibility-based priority per [replication](../../modules/networking/replication.md); keep downstream ≤ 64 KB/s average in the 150-bot soak."
- "Late-join a co-op activity per [destruction](../../modules/simulation/destruction.md): reconstruct the session's destruction log in ≤ 200 ms."
- "A two-player race where both finish, results are recorded, and a forced civilian hit fails the run."

## 6. Performance targets

| Metric | Target |
|---|---|
| Client frame rate | 120 fps on the console baseline (competitive preset), 60 fps on PC min |
| Input-to-photon latency | ≤ 25 ms at 120 fps; ≤ 50 ms at 60 fps |
| Server tick | 60 Hz for a 150-participant session at ≤ 12 ms CPU; 128 Hz for sessions of ≤ 48 at ≤ 6 ms CPU |
| Downstream per client | ≤ 64 KB/s average, ≤ 128 KB/s peak |
| Upstream per client | ≤ 16 KB/s |
| Lag compensation | ≤ 250 ms rewind |
| Hit registration | Server agrees with the client for ≥ 99% of hits at ≤ 150 ms RTT; verdict within one RTT + 1 tick |
| Streaming | A race at the high-speed gate without pop-in on the console baseline |
| Session find | Median ≤ 45 s per region at the target population |
| Server density | At least one full session per 16 vCPU |
| Availability | Backend ≥ 99.9%; the weekly content patches with zero downtime |

## 7. Exit criteria

- [ ] Public sessions on PC and consoles with cross-play.
- [ ] The weekly content has shipped at least one turnover as a live patch.
- [ ] §6 met in live telemetry for 4 consecutive weeks, including the 150-participant soak.
- [ ] Blind responsiveness rating ≥ 4/5 in a session at 100 ms RTT, 1% loss.
- [ ] Anti-cheat v2 in production.
- [ ] A civilian hit still fails a co-op activity when a second player is in it.
- [ ] Crash-free sessions ≥ 99.5%; server crash rate ≤ 1 per 20,000 sessions.
- [ ] Networking modules at their v2 Definitions of done.
- [ ] P1–P6 suites, including the 150-bot soak, run in CI.

## 8. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Server CPU over budget at 150 participants | Worse tick, higher cost | Tick gates from M1; spatial job partitioning on the server |
| Bandwidth when many players bunch up | Corrections the player can see | Priority, quantisation, per-client budgets, a bunch-up soak |
| Co-op invites rules the single-player game does not have | Activities stop matching their single-player rules | Shared rules and the civilian fail are tests, not suggestions |
| Live-ops agents publish bad content | A broken week | Every live change is human-approved, staged, and rolled back on a metric regression |
| Players treat bots as content | The city feels stuffed with dummies | Bots fill soaks and empty sessions; they are not named characters |
