# Decisions

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

| Date | Decision | Why |
|---|---|---|
| 2026-10-16 | Four rounds jump from three different heights: the lower tie-in (13 m drop), the upper tie-in and core roof (29 m) and the jib (43 m) | Each round is higher and windier, and the jump read grows with it |
| 2026-10-16 | Checkpoint at the top of each tier's ladder; a slab respawns there in under 3 s | "Land it or slab it" needs fast retries; phase 2 asks for checkpoints at each tier and a 3 s restart |
| 2026-10-16 | Falling off a beam is not a failure | The hands are honest: a fall is a jump you did not plan, and you can still steer for the water |
| 2026-10-16 | Score out of ten from line, speed and tilt; 9.5 and up is a ten | A clean landing is the score; the three parts can each be read and practised |
| 2026-10-16 | The day rounds have a crowd of three, the night run about twenty-four | Behaviour S scores landings in every round; the night run's party is the payoff |
| 2026-10-16 | Lachie's line is a subtitle | Dialogue is limited to the call and his one line, and no voice is approved yet |
| 2026-10-16 | Third-party content is CC0 only (fonts SIL OFL 1.1), listed in `content/CREDITS.md` | It ships in the game and the repo; the list keeps provenance, and OFL fonts ship with their licence |
| 2026-10-16 | Troy is the Quaternius universal base character for now: a 65-joint UE-style rig with 30 clips. His hi-vis singlet, shorts and boots are material tints on it. The fall plays Jump_Loop; the ladder climb and the hang are procedural poses until there are clips. The state-to-clip mapping is data in `content/meshes/troy/clips.ron` | A CC0 rigged figure with run, jump, crouch and swim clips gets Troy into the first build; only the mapping file changes when his own model arrives |
| 2026-10-16 | The Kenney low-poly props and site pieces are fine for the first build | They are CC0 and match the greybox's flat look; the deck and the site read as a party and a building site |
| 2026-10-16 | The derived crowd sounds are provisional stand-ins for Ollie to review: `crowd_ten_layered` as the crowd's "TEN!", `party_murmur_loop` as the murmur, and `crowd_shout_01` (with applause) as the cheer. `content/CREDITS.md` flags them as derived | No CC0 recording of a party crowd cheering or calling "ten" was found; layered and filtered stand-ins hold the places until there is one |
| 2026-10-16 | The tuning file is `content/tuning.ron`, with the rest of what the game loads | Everything the game reads at run time lives in `content/`, which packaging copies beside the executable |
| 2026-10-16 | Lachie's line and its speaker are string ids in `content/ui/strings.en.ron` | The subtitle goes through the UI's string table, so the line can be localised and changed without code |
| 2026-10-16 | Four screens: title, round select, pause (resume, back to the checkpoint, restart from the hoist, round select, quit to the title) and the result card | They cover the loop in `04-loop.md` and the restarts the design asks for, with nothing else to learn |
| 2026-10-16 | The HUD follows `07-look.md` (round and height top left, wind top right, the score card in the centre) and adds a compass along the top with the wind's bearing, toasts under it, prompts low centre and subtitles at the bottom. Until `mer_ui` has a ring widget and text shadows, the grip is the HUD meter bar instead of a ring, and labels sit on faint panels | The middle stays clear for the jump read. White type with no shadow is unreadable against the sky, so the panels stay until the UI can draw a shadow (`engine-improvements.md`) |
| 2026-10-16 | Each round's light is set in physical units: a mid-morning sun of 80,000 lux for tier one, a midday 100,000 lux for tier two, a low gold 40,000 lux for tier three, and a 0.3 lux moon with work lights in lumens for the night run, each with its own sky light and exposure | `07-look.md` asks for a time of day per round; physical units keep the engine's lighting and exposure honest |
