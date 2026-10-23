# Phase 3: a third-person action slice (P3a), then online (P3b)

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
| Game | A short third-person 3D action mission on one space, chosen when the phase is built |
| Players | P3a: 1, with bots. P3b: the same mission online, 2 to 16 players (players and bots) |
| Platforms | Windows, Linux (client); Linux dedicated servers |
| Engine goal | P3a: the single-player 3D action stack. P3b: the full competitive netcode stack and the verification gates that keep it honest |
| Previous phase | [P2: a 3D traversal game](phase-2-traversal.md) |
| Next phase | [P4: a streamed open world with vehicles](phase-4-open-world.md) |
| Overview | [Roadmap](README.md) |

## P3a and P3b

The build plan splits this phase in two (Ollie chose option C of the direction review on
2026-10-22). Both halves use the same game on the same space:

| Half | What it proves | Gate |
|---|---|---|
| **P3a** Single-player 3D slice | The mission played alone: a melee or ranged weapon, damage, bots that navigate and fight, characters at v1, impacts and tracers, the mission's fail and retry | The game is playable start to end with bots; the determinism double run passes on a 60 s recording |
| **P3b** Multiplayer on the slice | The same mission with 2 to 16 players over real UDP: replication, prediction and lag compensation, server validation, private sessions, multi-client Play, the 16-client net soak | The P3 → P4 gate in the [roadmap](README.md#52-phase-specific-gate-highlights) |

In §3, the **Half** column says which half each row belongs to. Rows marked P3a are needed
before any networking starts; rows marked P3b are the networking on top. In §4, M2 and M3 are P3a's
milestones run offline first; M1 and M4 are P3b.

## 1. What the phase game must be

The P3 game is one mission a player can finish in about 20 minutes, on one contained 3D space, with
a clear win and lose. Which game it is gets decided when the phase is built. It has to exercise:

- **Picture**: 3D, third person, the feel spec's on-foot camera (3.2 m back, 0.55 m off the
  shoulder, pulling in to 1.6 m while you attack or aim). Hazards at the edge of the space stay
  readable. Optional first person exists in the feel spec; the shipped view is over the shoulder.
- **A fight**: a melee weapon and a small set of ranged weapons (hitscan and projectile), damage,
  and the mission's fail and retry.
- **Opponents**: a few authored enemies with perception and cover, and combat bots that can fill a
  session for the soak.
- **One short scripted beat** that ends the mission, played from data.
- **Civilians, if the game has any, are never a valid target**: the rule is a test.
- For P3b, the same space as a private dedicated-server session so the 16-client gate has somewhere
  to run. The soak is how the phase proves netcode; it is not a second mode.

## 2. Scope

**Out of scope**: an open world, driving (vehicles arrive in P4), city-scale systems, consoles,
persistence beyond the mission result.

**Who makes it**: Agents generate the space, the characters, the weapons, the UI and the impact
sounds. One person approves each batch, and a person signs any voice line that ships. Agents write
the source in their own harness, and the [asset database](../../modules/assets/asset-database.md)
records its provenance. The [asset pipeline](../../modules/assets/asset-pipeline.md) cooks it.
[Character rendering](../../modules/rendering/character-rendering.md) draws the cast. The
[audio engine](../../modules/audio/audio-engine.md) plays the fight.
[Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) runs the closing beat.

## 3. Engine modules and maturity

Everything from P2 carries forward. New or hardened in P3:

| Module | Level | Half | What P3 needs |
|---|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | ↑ | P3a, P3b | P3a: deterministic mode for the 60 s double run. P3b: latency-critical priorities for input and network jobs; one-frame-in-flight competitive mode |
| [Math](../../modules/core/math.md) | ↑ | P3b | Cross-platform deterministic float mode, quantised vectors and quaternions |
| [ECS](../../modules/core/ecs.md) | ↑ | P3b | Rollback-grade snapshots of predicted columns |
| [Platform](../../modules/core/platform.md) | ↑ | P3a | Raw high-poll mouse input, high-resolution timestamps on every input event |
| [Reflection](../../modules/core/reflection.md) | ↑ | P3b | Replication attributes (quantisation, priority, owner-only) |
| [RHI](../../modules/rendering/rhi.md) | ↑ | P3a | Low-latency present, frame-pacing markers |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | ↑ | P3a | Full PSO precompile; zero runtime shader compiles during the mission |
| [Character rendering](../../modules/rendering/character-rendering.md) | v1 | P3a | The cast, with a LOD chain and readable silhouettes |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | ↑ | P3a | Competitive preset: no frame generation, minimal motion blur, low-latency TAA |
| [VFX](../../modules/rendering/vfx.md) | ↑ | P3a | Melee impacts, muzzle flash and tracers, impacts by surface |
| [Physics](../../modules/simulation/physics.md) | ↑ | P3a, P3b | P3a: batched queries, CCD for projectiles, determinism mode. P3b: `RewindBuffer` |
| [Animation](../../modules/simulation/animation.md) | ↑ | P3a, P3b | P3a: aim offsets. P3b: animation network sync (state + phase) |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | P3a | Weapon readability, footsteps by surface |
| [Navigation](../../modules/game-ai/navigation.md) | v1 | P3a | Tiled navmesh, path queries, off-mesh links for mantles and ladders |
| [Behaviour](../../modules/game-ai/behavior.md) | v1 | P3a | The authored enemies, plus combat bots that fill the soak: perception, cover, difficulty tiers |
| [Input](../../modules/gameplay/input.md) | ↑ | P3a, P3b | P3a: aim assist framework (controller), input recording for bots. P3b: timestamped `InputFrame` |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | ↑ | P3a, P3b | P3a: the weapons, damage, the mission's fail and retry. P3b: prediction keys |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | ↑ | P3a, P3b | P3a: HUD, mission objectives. P3b: a session browser for the private session |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | P3a | Look in cm/360, aim-assist tiers, upscaler and frame cap, competitive locks visible, subtitles, profile roam without graphics |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | ↑ | P3a | The closing beat, played from data |
| [Transport](../../modules/networking/transport.md) | v1 | P3b | Reliable/unreliable channels, encryption, bit packing, `NetConditioner`, server socket batching |
| [Replication](../../modules/networking/replication.md) | v1 | P3b | Component replication, relevancy at 16 clients with priority, delta compression, RPCs, replay log |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | v1 | P3b | Prediction and reconciliation for pawns and weapons, interpolation buffers, server rewind ≤ 250 ms, hit claims and verdicts, clock sync |
| [Anti-cheat](../../modules/networking/anti-cheat.md) | v1 | P3b | Server validation of movement and hits; the client does not decide the mission's outcome |
| [Online services](../../modules/networking/online-services.md) | v1 | P3b | Dedicated server allocation, private sessions, parties, accounts, region ping beacons |
| Editor shell (studio) | ↑ | P3b | Multi-client PIE with simulated latency/loss per client; net debug overlays |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | ↑ | P3b | Multi-world sessions (server + N clients), net stats, hit-registration traces |
| [Verification](../../modules/ai-tooling/verification.md) | ↑ | P3a, P3b | P3a: playtest bots, the determinism double run. P3b: 16-client net soaks under conditioners, hit-registration tests, server tick gates |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | ↑ | P3b | Dedicated server container images |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | v1 | P3a, P3b | P3a: crash and hang reports, perf telemetry, mission analytics. P3b: network telemetry, remote config |

## 4. Milestones

| Milestone | Half | Deliverables | Done when |
|---|---|---|---|
| M1 Net skeleton | P3b | Transport v1, replication of transforms, listen server and dedicated server, multi-client PIE, conditioner | 2 clients move on the greybox space at 60 Hz under 150 ms RTT, 2% loss, with interpolation |
| M2 The fight | P3a, then P3b | The weapons and damage, the authored enemies, one playable beat of the mission; online, prediction and lag compensation for the weapons | P3a: the beat plays offline with bots. P3b: 8-client internal playtest; hit registration agrees with the client claim ≥ 99% at ≤ 150 ms RTT; blind feel rating ≥ 3.5/5 |
| M3 Mission complete | P3a, then P3b | The mission start to end, bots, the closing beat; server snapshot replay of the mission | P3a gate (above). P3b: the mission finishes in a 1-hour soak; bot completion nightly |
| M4 Sessions | P3b | Private sessions, parties, a server in 2 regions, telemetry, anti-cheat v1, the 16-client soak | Closed playtest with external players and bot fill |
| M5 Ship | P3b | The mission released, with the netcode gates green | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a network lead (protocol, security, protected area), a designer for the
mission, and one approver for the generated cast, the space and the sound. Agents make the models,
the animation, the audio and the UI.

**Agents**

- *Gameplay implementers* build the weapons on prediction keys, each with a replay test and (from P3b) a hit-registration test.
- *Bot agents* build the enemies and the soak bots.
- *Netcode implementers* (P3b) build transport, replication and prediction. Every change runs the netcode test matrix (latency 0–250 ms, jitter, loss 0–5%, tick 30/60 Hz).
- *Security reviewer agent* (P3b) flags trust-boundary violations for the network lead.
- *Backend agents* (P3b) build the session service in its own repository with load tests.

**Key practice**: every replicated or predicted feature has a headless test that runs a server and N
clients under conditioners and reports misprediction and hit-disagreement rates.

**Example agent-sized tasks**

- "Implement `LagCompensator` per [prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) using physics `RewindBuffer`; add tests at 50/150/250 ms RTT for a melee hit."
- "Keep 16-client downstream ≤ 24 KB/s per client in the soak."
- "Script the mission's closing beat as a server-authoritative event, with a mission-runner bot."

## 6. Performance targets

| Metric | Target |
|---|---|
| Client frame rate | 120 fps on PC min (competitive preset), 240 fps on PC high |
| Input-to-photon latency | ≤ 25 ms at 120 fps (PC high), ≤ 35 ms on PC min; feel-spec fire press ≤ 33 ms to muzzle and hit |
| Server tick (P3b) | 60 Hz, ≤ 3 ms CPU per tick for 16 clients |
| Downstream per client (P3b) | ≤ 24 KB/s average, ≤ 48 KB/s peak |
| Upstream per client (P3b) | ≤ 8 KB/s |
| Hit registration (P3b) | Server verdict agrees with the client claim ≥ 99% at ≤ 150 ms RTT |
| Misprediction (P3b) | < 5 cm visible correction for ≥ 99% of corrections |
| Session join (P3b) | Median ≤ 60 s in the closed playtest |
| Server (P3b) | 16 sessions per 8-vCPU VM |

## 7. Exit criteria

P3a:

- [ ] The mission playable start to end offline, with bots.
- [ ] The determinism double run passes on a 60 s recording of the mission.
- [ ] §6 client targets met.

P3b:

- [ ] The mission released, playable offline and as a private session, with dedicated servers in at least 2 regions.
- [ ] §6 targets met under the conditioner matrix and in playtest telemetry.
- [ ] Blind playtest rating for responsiveness ≥ 4/5 at 100 ms RTT, 1% loss.
- [ ] Zero client-authoritative gameplay state (security review signed off by the network lead).
- [ ] Netcode test matrix and 16-client soaks run nightly and stay green for 10 nights.
- [ ] Crash-free sessions ≥ 99.5%; server crash rate ≤ 1 per 10,000 sessions.
- [ ] P1–P3 replay suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| The soak turns the mission into a different game | The shipped mode is the mission; bots exist to fill the 16-client gate, and the mission-runner is the playtest that must pass |
| Netcode correct in tests but poor feel live | Telemetry on mispredictions and hit disagreements; weekly blind playtests from M2 |
| Agents introduce subtle client trust | Security reviewer agent plus mandatory human review of networking code |
| Server tick blows budget as the enemies' behaviour grows | Server tick perf gate per change |
| P3a code assumes a single player and has to be rewritten for P3b | P3a builds on prediction-ready gameplay APIs (prediction keys, server-authoritative mission state) even while it runs offline |
| A melee-only fight is too thin to stress hitscan | The ranged weapons run in the bot soak |
