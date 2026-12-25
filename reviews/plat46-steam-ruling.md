# PLAT-46 ruling: Steam while a game runs

Decision Maker (delegated), Claude Opus 5.6, 2026-12-25. Not Ollie's. The question was how a game built on the
engine reaches Steam while it runs, when Valve's SDK may not be redistributed. The ruling was given before the
code was written: **it approves the design, not unseen code.**

1. **Option A.** Run-time store calls are in-process, through a library the game supplies. The packaging
   spec's "process-isolated" row is amended; upload and import stay isolated.
2. **Place.** `euc_platform`, with no change to `layers.ron`. The trait is `PlatformServices` and replaces the
   struct the platform spec had; there is no second API. Sign-in token, entitlement and presence return
   `Unsupported` until a filed work package (PLAT-47). `LocalStore` serves achievements, cloud files and
   scores where there is no store. The `steam` feature is off by default and native only. `check-server`
   could not see a feature, so it gains a refusal for `shared` and `server` crates.
3. **Conditions.**
   - *Valve material.* No SDK file, header or copied text in the repository, and agents get no SDK headers.
     Declare from public documentation, cite each source, and list what is not documented as unverified.
   - *Loading.* A full path beside the executable, never a search path. Resolve every symbol before starting
     Steam. Name the versions supported, and refuse others by listing the missing symbols. Never unload.
   - *Unsafe.* One module, a `SAFETY` comment on each block, the size of a callback checked before it is
     read, layouts asserted for each system.
   - *Failure.* A missing library, client or licence is a typed error, never a panic. The game chooses
     `LocalStore`. Local results are not sent to Steam later.
   - *App id.* Steam's id is checked against the configured one. "Restart through Steam" is a result, and the
     engine never exits. `steam_appid.txt` is never written or shipped.
   - *Threading.* One `SteamStore` in a process, on one thread, pumped once a frame without blocking. Results
     and the overlay are events. The game decides whether to pause.
   - *Tests.* A fake library runs in `xtask ci`: success, each failure, a callback of the wrong size and a
     missing symbol.
4. **Docs.** A guide page on setup, shipping the library with `--runtime`, and falling back. `KnownDir::Saves` is
   under folders Auto-Cloud can watch, but is `Saves` on Windows and macOS and `saves` on Linux. Use Auto-Cloud or
   cloud files for a given save, not both. `LocalStore` stays outside the folder that is copied.
5. **Status.** `review` is allowed, `done` is not. Say "tested against a fake library only; never run against
   Steam". The two person checks in PLAT-46 stay open.
