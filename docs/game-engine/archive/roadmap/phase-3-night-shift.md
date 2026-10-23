# Phase 3: *Night Shift* (the *Spanner* deck)

> **Archived.** This roadmap is superseded by the build plan, [`docs/game-engine/build/`](../../build/README.md),
> which sets the order of work. It is kept because module specs and the build plan cite its phase
> levels, budgets and gates (P1 to P7).

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Game | *Night Shift*: the Main *Spanner*, one skeleton deck and the apron under it |
| Players | 1 for the mission; the same deck is the 16-client netcode gate (players and bots) |
| Platforms | Windows, Linux (client); Linux dedicated servers |
| Engine goal | The full competitive netcode stack and the verification gates that keep it honest |
| Previous phase | [P2 *Sky Pool Drop*](phase-2-sky-pool.md) |
| Next phase | [P4 *Scrub Derby*](phase-4-scrub-derby.md) |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

*Night Shift* is one shift you can finish. The late shift starts on the deck and ends on the apron, when Vince Conti names you Spanner, or it ends early if the charge goes off over the casinos. About 18–25 minutes, then the credits of that night. You do not need Conti Jobs to have played a complete game. The 16-client soak is how this phase proves netcode. It is not a second mode, and it is not the game you boot.

**Picture**: 3D, third person, behind Troy. The feel spec's on-foot camera: 3.2 m back, 0.55 m off the shoulder, pulling in to 1.6 m while you swing or aim. The open edge of the deck stays readable so the neon below is the threat, not a backdrop you can fall into by surprise. Optional first person exists in the feel spec. The shipped view is over the shoulder.

## 2. Game design and scope

**Look and feel**: Night, on the clock, site vest on. A mid-level open deck of the Night Shift tower: bare slab, rebar, the casinos of Neon Dirt lit under the edge, concrete teeth above where the light stops. The apron afterwards is dust, empty hands, and a matte-black Galah Scrub Cruiser. Footsteps on open slab, the spanner, then Conti, quiet. Frost does not speak. The screen is tight on Troy and the three-person cell. The glow under the deck is the thing you are stopping.

**The session**: The shift starts on its own. Move, climb, and stop Karen Doyle, Diane Marsh and Pat Reeves before their C4 goes off over the casinos. Pat falls to the adjustable spanner. You win when Conti names you on the apron. You lose if the charge goes off, or if you don't come off that deck. You play it again to get through cleaner, and to hear the name land. A private session of the same deck exists so the netcode gate can run; the story you finish is still this one shift.

**Content**

- One space: the Night Shift tower's open deck and the apron. The wiki's length for *Spanner* is about 18–25 minutes.
- Troy, the three-person cell (heads and faces covered), Conti, Frost, the Cruiser as the apron ending (ride as a beat, not a driving model; vehicles arrive in P4).
- The fight weapon is the adjustable spanner, plus fists. The vertical slice's six guns (Nail Gun, Mallee .38, Ironbark 9, Brolga Shift SMG, Mallee Pump 12, Brolga R-7 Carbine) are the first weapon set the server validates, fired by bots in the netcode soak on this deck. The mission itself is the spanner, as written.
- Civilians are never a target. The casinos under the deck are not a shooting gallery.
- Offline play with bots, and a closed dedicated-server session of the same deck so the 16-client gate has somewhere to run. Parties can join that session. There is no deathmatch, domination or free-for-all mode.

**Out of scope**: *Back-Seat Roster* and the rest of Conti Jobs, the open city, driving, heat beyond what this deck needs to end the scene, consoles, persistence beyond the mission result. Civilians under the deck are never a target.

**Who makes it**: Agents generate the deck, the apron, Troy, the covered faces of the cell, Conti, Frost, the Cruiser as a prop, the spanner, the UI and the impact sounds. One person approves the batch, and a person signs the voice of the naming beat. The Brochure voice is not in this slice; Conti's line is, and it is not an agent improvisation that ships unsigned. Agents write the source in their own harness, and the [asset database](../../modules/assets/asset-database.md) records its provenance. The [asset pipeline](../../modules/assets/asset-pipeline.md) cooks it. [Character rendering](../../modules/rendering/character-rendering.md) draws the cast. The [audio engine](../../modules/audio/audio-engine.md) plays the slab and the spanner. [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) runs the apron beat.

## 3. Engine modules and maturity

Everything from P2 carries forward. New or hardened in P3:

| Module | Level | What P3 needs |
|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | ↑ | Latency-critical priorities for input and network jobs; one-frame-in-flight competitive mode |
| [Math](../../modules/core/math.md) | ↑ | Cross-platform deterministic float mode, quantised vectors and quaternions |
| [ECS](../../modules/core/ecs.md) | ↑ | Rollback-grade snapshots of predicted columns |
| [Platform](../../modules/core/platform.md) | ↑ | Raw high-poll mouse input, high-resolution timestamps on every input event |
| [Reflection](../../modules/core/reflection.md) | ↑ | Replication attributes (quantisation, priority, owner-only) |
| [RHI](../../modules/rendering/rhi.md) | ↑ | Low-latency present, frame-pacing markers |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | ↑ | Full PSO precompile; zero runtime shader compiles during the mission |
| [Character rendering](../../modules/rendering/character-rendering.md) | v1 | Troy, the cell, Conti and Frost, with a LOD chain and readable silhouettes on the deck |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | ↑ | Competitive preset: no frame generation, minimal motion blur, low-latency TAA |
| [VFX](../../modules/rendering/vfx.md) | ↑ | Spanner impact, muzzle flash and tracers for the soak guns, impacts by surface |
| [Physics](../../modules/simulation/physics.md) | ↑ | `RewindBuffer`, batched queries, CCD for projectiles, determinism mode |
| [Animation](../../modules/simulation/animation.md) | ↑ | Animation network sync (state + phase), aim offsets |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | The spanner, footsteps on open slab, the apron |
| [Navigation](../../modules/game-ai/navigation.md) | v1 | Tiled navmesh, path queries, off-mesh links for the deck's mantles and ladders |
| [Behaviour](../../modules/game-ai/behavior.md) | v1 | The cell, plus combat bots that fill the soak: perception, cover, difficulty tiers |
| [Input](../../modules/gameplay/input.md) | ↑ | Timestamped `InputFrame`, aim assist framework (controller), input recording for bots |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | ↑ | The spanner and the six slice guns, damage, prediction keys, the mission's fail and retry |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | ↑ | HUD, mission objectives, a session browser for the closed deck |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | Look in cm/360, aim-assist tiers, upscaler and frame cap, competitive locks visible, subtitles, profile roam without graphics |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | ↑ | The apron beat: Conti names you, with the Cruiser as a ride beat |
| [Transport](../../modules/networking/transport.md) | v1 | Reliable/unreliable channels, encryption, bit packing, `NetConditioner`, server socket batching |
| [Replication](../../modules/networking/replication.md) | v1 | Component replication, relevancy at 16 clients with priority, delta compression, RPCs, replay log |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | v1 | Prediction and reconciliation for pawns and the spanner, interpolation buffers, server rewind ≤ 250 ms, hit claims and verdicts, clock sync |
| [Anti-cheat](../../modules/networking/anti-cheat.md) | v1 | Server validation of movement and hits; the client does not decide the cell's fate |
| [Online services](../../modules/networking/online-services.md) | v1 | Dedicated server allocation, private sessions, parties, accounts, region ping beacons |
| Editor shell | ↑ | Multi-client PIE with simulated latency/loss per client; net debug overlays |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | ↑ | Multi-world sessions (server + N clients), net stats, hit-registration traces |
| [Verification](../../modules/ai-tooling/verification.md) | ↑ | Playtest bots, 16-client net soaks under conditioners, hit-registration tests, server tick gates |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | ↑ | Dedicated server container images |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | v1 | Crash and hang reports, perf and network telemetry, mission analytics, remote config |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Net skeleton | Transport v1, replication of transforms, listen server and dedicated server, multi-client PIE, conditioner | 2 clients move on the greybox deck at 60 Hz under 150 ms RTT, 2% loss, with interpolation |
| M2 The deck | Prediction, the spanner with lag compensation, the three-person cell, one playable beat of *Spanner* | 8-client internal playtest; hit registration agrees with the client claim ≥ 99% at ≤ 150 ms RTT; blind feel rating ≥ 3.5/5 |
| M3 Mission complete | *Spanner* from deck to apron, bots, server snapshot replay of the mission | The mission finishes in a 1-hour soak; bot completion nightly |
| M4 Sessions | Private sessions, parties, a server in 2 regions, telemetry, anti-cheat v1, the 16-client soak | Closed playtest of the deck with external players and bot fill |
| M5 Ship | The mission released, with the netcode gates green | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a network lead (protocol, security, protected area), a designer for the shift, and one approver for the generated cast, the deck and the sound. A person signs Conti's naming. Agents make the models, the animation, the audio and the UI.

**Agents**

- *Netcode implementers* build transport, replication and prediction. Every change runs the netcode test matrix (latency 0–250 ms, jitter, loss 0–5%, tick 30/60 Hz).
- *Gameplay implementers* build the spanner and the six guns on prediction keys, each with a replay test and a hit-registration test.
- *Bot agents* build the cell and the soak bots.
- *Security reviewer agent* flags trust-boundary violations for the network lead.
- *Backend agents* build the session service in `services/` with load tests.

**Key practice**: every replicated or predicted feature has a headless test that runs a server and N clients under conditioners and reports misprediction and hit-disagreement rates.

**Example agent-sized tasks**

- "Implement `LagCompensator` per [prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) using physics `RewindBuffer`; add tests at 50/150/250 ms RTT for a spanner hit on the deck."
- "Keep 16-client downstream ≤ 24 KB/s per client in the deck soak."
- "Script *Spanner* so Pat falling and Conti's empty-handed naming are server-authoritative beats, with a mission-runner bot."

## 6. Performance targets

| Metric | Target |
|---|---|
| Client frame rate | 120 fps on PC min (competitive preset), 240 fps on PC high |
| Input-to-photon latency | ≤ 25 ms at 120 fps (PC high), ≤ 35 ms on PC min; feel-spec fire press ≤ 33 ms to muzzle and hit |
| Server tick | 60 Hz, ≤ 3 ms CPU per tick for 16 clients |
| Downstream per client | ≤ 24 KB/s average, ≤ 48 KB/s peak |
| Upstream per client | ≤ 8 KB/s |
| Hit registration | Server verdict agrees with the client claim ≥ 99% at ≤ 150 ms RTT |
| Misprediction | < 5 cm visible correction for ≥ 99% of corrections |
| Session join | Median ≤ 60 s in the closed playtest |
| Server | 16 deck sessions per 8-vCPU VM |

## 7. Exit criteria

- [ ] *Spanner* released, playable offline and as a private session, with dedicated servers in at least 2 regions.
- [ ] §6 targets met under the conditioner matrix and in playtest telemetry.
- [ ] Blind playtest rating for responsiveness ≥ 4/5 at 100 ms RTT, 1% loss.
- [ ] Zero client-authoritative gameplay state (security review signed off by the network lead).
- [ ] Netcode test matrix and 16-client soaks run nightly and stay green for 10 nights.
- [ ] Crash-free sessions ≥ 99.5%; server crash rate ≤ 1 per 10,000 sessions.
- [ ] P1–P3 replay suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| The soak turns the deck into a different game | The shipped mode is *Spanner*; bots exist to fill the 16-client gate, and the mission-runner is the playtest that must pass |
| Netcode correct in tests but poor feel live | Telemetry on mispredictions and hit disagreements; weekly blind playtests from M2 |
| Agents introduce subtle client trust | Security reviewer agent plus mandatory human review of networking code |
| Server tick blows budget as the cell's behaviour grows | Server tick perf gate per change |
| The spanner fight is too thin to stress hitscan | The six slice guns run in the bot soak; the mission stays the spanner |
