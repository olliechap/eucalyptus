# Phase 6: *Open City Sessions* (the same city, with other people)

> **Archived.** This roadmap is superseded by the build plan, [`docs/game-engine/build/`](../../build/README.md),
> which sets the order of work. It is kept because module specs and the build plan cite its phase
> levels, budgets and gates (P1 to P7).

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Game | *Open City Sessions*: drop into Aus Vegas with other people for a race or a Count Night. Same map, same Troy, same toys |
| Players | The wiki's drop-in is two players, for races and Count Night. The engine gate is a 150-participant session at 60 Hz, and 128 Hz sessions of 48 or fewer |
| Platforms | PC and consoles, cross-play |
| Engine goal | The P3 netcode, the P4 world and the P5 city, at session scale, operated live |
| Previous phase | [P5 *Aus Vegas*](phase-5-aus-vegas.md) |
| Next phase | [P7 *Aus Vegas Online*](phase-7-aus-vegas-online.md) |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

This is Aus Vegas with another person in it, and a night of that is a finished session. You do not need a persistent bed or a shard to have played it. The single-player city from P5 is still there when you leave.

**Picture**: The same third-person cameras as P5. A race uses the chase cam from the Derby. A Count Night uses the on-foot camera, tightening when you aim. Other players are people on that camera, not a new view.

## 2. Game design and scope

**Look and feel**: The P5 city, unchanged. Neon Dirt at night, the fringe in the day or after dark, the Drag's imported palms, bare towers. The new sound is another player on proximity voice, under the PA and the radio you already know. A punter on a casino floor is still not a target. The screen is the city you already finished, with someone else on the course or in the count room.

**The session**: You join, you do one thing, you leave. A race from a board that already exists (the Derby, Nor's other three, UTE ENDLESS, Wombat Road, the sprints), or one Count Night: pager, a casino, two crew seats, the count, the boom, the split. A Count Night is 10–15 minutes. A race is one round. You are done when the book pays or the casino goes cold. You come back because the casino rotates and, once the weekly board is live, Monday at half four puts up three new headlines. The 150-participant soak fills the city so the server is proven. Those fillers are not the game you invited a friend to.

**What you can join**

- Races from the boards P4 and P5 already built, with a second player: Scrub Derby and the rest of Nor's board, UTE ENDLESS, Wombat Road, the sprints and time trials the wiki lists. The mount, the ute and the bet behave as they do alone.
- Count Night, with a second player in the two crew seats the heist already has. The pager, the ten casinos (nine on the Drag plus the Royal Sandstone), the three ways in, the count, the boom, and the split at the fringe yard stay the single-player rules. Punters are never targets. Guns on the floor raise Redline heat. Conti still does not come.
- The session can hold other people elsewhere in the same *Open City* (the Drag, the fringe, a second race). Interest management exists so the client only replicates who is relevant.

**How the engine gate fits**

- 150 participants at 60 Hz is the soak: players plus bots filling *Open City* so replication v2, bandwidth and server tick are proven on this map. The bots are not a faction and not a mode.
- Sessions of 48 or fewer run at 128 Hz. A race or a Count Night is the small session. The tick budget is the engine's; the wiki does not describe a 48-player heist.
- The weekly Swing Sheet bounty board (tier B) is the live-ops content: three headline jobs a week, turned over Monday at half four, patched onto the live city. Twelve weekly sets rotate.

**Out of scope**: persistent properties, server meshing, a second map, battle-royale rules (no drop, no loot table, no shrinking zone, no last player standing). Those rules are not in the wiki. Persistence is P7.

**Who makes it**: Almost nothing new is drawn. The city, the birds and the weapons are the P5 library. Agents generate the session UI, the weekly Swing Sheet headlines, and any prop the Monday board needs that the city does not already have. A person approves every live headline before Monday. The [asset database](../../modules/assets/asset-database.md) checks those few new bits like any other agent-made asset. [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) delivers the pager and the board. [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) ships the turnover. [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) is where a regression becomes a task. Live-ops agents work tasks from the [agent orchestration](../../modules/ai-tooling/agent-orchestration.md) board. A person still approves the patch.

## 3. Engine modules and maturity

Everything from P5 carries forward. New or hardened in P6:

| Module | Level | What P6 needs |
|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | ↑ | Server-mode scheduling tuned for 128 Hz; latency-critical lanes on clients |
| [World partition](../../modules/world/world-partition.md) | ↑ | Server-side spatial partition feeding interest management; data layers for the active Count Night casino and the race route |
| [Terrain and foliage](../../modules/world/terrain-foliage.md) | v2 | The Zone frame, with foliage LOD consistent across clients on a race |
| [Time and weather](../../modules/world/time-weather.md) | ↑ | Networked weather and time for the session, including the Derby night round |
| [Character rendering](../../modules/rendering/character-rendering.md) | ↑ | Other players at range, with a readable silhouette; the 150-participant LOD budget |
| [Physics](../../modules/simulation/physics.md) | ↑ | Server rewind for a full session within budget; batched hitscan |
| [Vehicles](../../modules/simulation/vehicles.md) | v2 | Networked ute, bike and emu at session scale; prediction for rider and passenger |
| [Destruction](../../modules/simulation/destruction.md) | v2 | Server-authoritative destruction log, deterministic replay, late-join catch-up |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | Voice playback, the race mix, footstep priority when the session is full |
| [Input](../../modules/gameplay/input.md) | v2 | Cross-play aim assist fairness, input-device telemetry |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | Voice rows, push-to-talk, session lock reasons, the allow-listed settings event on dashboards |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | ↑ | Session join and leave, race starts, Count Night stages, the two crew seats, spectating a race |
| [Transport](../../modules/networking/transport.md) | v2 | Server socket scaling, congestion control under load, relay support |
| [Replication](../../modules/networking/replication.md) | v2 | Interest management and priority for 150 participants and the city's replicated entities, delta compression, per-client bandwidth budgets |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | v2 | 60/128 Hz tick, adaptive interpolation, bounded rewind, hit-claim validation throughput |
| [Anti-cheat](../../modules/networking/anti-cheat.md) | v2 | Statistical detection, client integrity plugin, replay review, enforcement |
| [Online services](../../modules/networking/online-services.md) | v2 | Fleet autoscaling, session finding, parties, cross-play identity, proximity voice, entitlements |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | ↑ | The weekly Swing Sheet board and the Count Night pager, delivered live |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | ↑ | Live-ops tasks for harness agents: telemetry triage, bounty-board proposals, hotfix preparation (human-approved) |
| [Verification](../../modules/ai-tooling/verification.md) | ↑ | 150-client bot soaks, server tick gates at 60/128 Hz, exploit-finding bots, cross-play tests |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | v2 | Live patches without downtime, the weekly board as content, multi-platform submission |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | v2 | Real-time dashboards, remote config, regression auto-filing |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Session skeleton | Replication v2, server socket scaling, 150 bot clients in greybox *Open City* | 150 bots at 60 Hz, server CPU ≤ 8 ms/tick, bandwidth inside budget |
| M2 Two-player slice | A Scrub Derby and a Count Night with a second player, on the P5 city, destruction and vehicles included | §6 latency and hit-registration targets met; feel rating ≥ 4/5 |
| M3 Boards and the small tick | The race boards, Count Night's casino rotation, 128 Hz on sessions of 48 or fewer, voice, parties, cross-play | Closed beta across regions |
| M4 Live board | Anti-cheat v2, live patching, the weekly Swing Sheet board, dashboards | A Monday turnover ships with no downtime |
| M5 Launch | Public sessions | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a network lead, a security lead, a live-ops director, and the designer who already owns the races and Count Night. One person approves each Monday's headlines. Agents write the headlines, the session UI and the patches. There is no art staff on this phase.

**Agents**

- *Scale implementers* work on replication, transport and prediction v2 against the 150-bot soak. Every change reports server CPU, bandwidth and hit-disagreement.
- *Exploit-hunting bots* search the existing map for stuck spots, boom skips and Count Night bag duplication.
- *Anti-cheat agents* evaluate detection on labelled replays. Enforcement stays with human analysts.
- *Live-ops agents* propose the next week's three headlines as content diffs. Humans approve every live change.
- *Backend agents* load-test the fleet and the session finder.

**Key practice**: every merge to networking, gameplay or world code is followed by a nightly soak of a full session and of a two-player Derby, with hard gates on tick, bandwidth, hit agreement and the civilian-safety rule.

**Example agent-sized tasks**

- "Add distance- and visibility-based priority per [replication](../../modules/networking/replication.md); keep downstream ≤ 64 KB/s average in the 150-bot *Open City* soak."
- "Late-join a Count Night per [destruction](../../modules/simulation/destruction.md): reconstruct the session's destruction log in ≤ 200 ms, and do not reset the count-room bar."
- "A two-player Derby where the second rider is the punter Jarrod would have been: both finish, the book pays the winner, and a forced civilian hit fails the run."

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
| Streaming | A race at the high-speed gate, and the Flying Doc plane where P5 has it, without pop-in on the console baseline |
| Session find | Median ≤ 45 s per region at the target population |
| Server density | At least one full session per 16 vCPU |
| Availability | Backend ≥ 99.9%; the weekly board patches with zero downtime |

## 7. Exit criteria

- [ ] Public sessions on PC and consoles with cross-play. A two-player race and a two-player Count Night are the modes a person can start.
- [ ] The weekly Swing Sheet board has shipped at least one turnover as a live patch.
- [ ] §6 met in live telemetry for 4 consecutive weeks, including the 150-participant soak.
- [ ] Blind responsiveness rating ≥ 4/5 in a session at 100 ms RTT, 1% loss.
- [ ] Anti-cheat v2 in production.
- [ ] A punter hit still fails Count Night when a second player is in the crew.
- [ ] Crash-free sessions ≥ 99.5%; server crash rate ≤ 1 per 20,000 sessions.
- [ ] Networking modules at their v2 Definitions of done.
- [ ] P1–P6 suites, including the 150-bot soak, run in CI.

## 8. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Server CPU over budget at 150 participants | Worse tick, higher cost | Tick gates from M1; spatial job partitioning on the server |
| Bandwidth when many riders bunch on the Drag | Corrections the player can see | Priority, quantisation, per-client budgets, a Drag bunch-up soak |
| Co-op invites rules the single-player game does not have | Count Night stops being Count Night | The two crew seats, the civilian fail, and Conti's absence are tests, not suggestions |
| Live-ops agents publish a bad headline set | A broken Monday | Every live change is human-approved, staged, and rolled back on a metric regression |
| Players treat bots as content | The city feels stuffed with dummies | Bots fill soaks and empty sessions; they are not named characters |
