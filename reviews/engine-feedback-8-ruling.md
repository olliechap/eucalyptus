# Engine feedback 8 ruling: what was still open, and Direct3D 12's compiled shaders on disk

Decision Maker (delegated), Claude Opus 5.6, 2026-12-26. Not the owner's.

## 1. RHI-54: the design and its `unsafe` code

Made before the tests were run, by reading the design and the code. **The design is sound and the `unsafe` code
passes, under these conditions:**

1. **A record that the driver accepted the pipeline.** Its key is a BLAKE3 hash over the whole pipeline description with
   its full WGSL, the features, limits and downlevel flags, the instance's flags, the `wgpu` version and the hash of the
   compiler's file. A pipeline comes from the file only with that record and with the same HLSL, derived again, for each
   stage.
2. **An `Internal` error scope on native, on both paths.** Any error or a lost device stores nothing.
3. **The checks `wgpu` makes at a draw are lost for a passthrough shader** (late buffer sizes, push constants that must be
   set). That is acceptable in shipped builds only: with `api_validation` or in a debug build the ordinary path runs, and
   only tests may override that. Pipelines with dynamic offsets are refused.
4. **`wgpu`'s steps are copied exactly:** the overrides processed twice, the fragment entry given to the vertex stage,
   multisampling, empty groups dropped and entries sorted, the special constants always, and the compiler's flags.
5. **`D3DCompile` is found in the module already loaded** (`GetModuleHandleExW`, `GetProcAddress`), never imported at
   load, and its file is hashed.
6. **Every kept shader is checked:** its hash, the `DXBC` magic and the length in its header. Bytes are copied before
   the compiler's blob is released.
7. **One shader is compiled for the file at a time, only while nothing waits.** Closing the game drops the rest.
8. **One module,** a safety comment on each block, a fuzz target for the file as `pso_decode` has, and the file's tests
   run under Miri.

**Off by default.** `rhi.dx12_shader_cache` has the game's scope, needs a restart and says in its help that it is untried
on real Windows. Turning it on by default needs runs on real Windows computers and a new ruling.

**`review` on Wine's evidence.** The package's line "It cannot go to `review` without them" gave way to this: the HLSL
equal to `wgpu`'s for every pipeline in the tests that ran; those tests off, cold and warm, with a hit count; tests for
points 1 to 3, a damaged file, another compiler and another `wgpu` version; cold and warm times; the compiler's version;
and the failure that was there before, filed. What `done` needs is in RHI-54. Entry 25 stays **partly built**, and the
owner is told that it is off and why.

**Dependencies.** `windows` 0.62, `naga`'s `hlsl-out` and `wgpu-naga-bridge` 31 as direct dependencies are accepted: the
lock gains no crate, so the vet store needs no entry. This is also the delegated architect approval for the `euc_rhi`
protected area, for this change only.

**The newer compiler** is a package of its own, RHI-56.

## 2. Everything else in the change

The Decision Maker read the code, the documents and the picture of the walkers before and after; it ran nothing.

| Package | Ruling |
|---|---|
| KERN-61, AUD-32, PLAT-51 | Accepted at `review` |
| POST-41 | Accepted at `review`. **Look approved:** the bands behind the walkers are gone and only faint dots remain. Bounds: mean FLIP 0.038 at scale 0.5 and 0.0415 at 0.67, ghosted pixels 0.0051 and 0.0064 |
| RHI-54 | Accepted at `review`, off by default, on section 1's conditions |
| LGT-65 | Accepted at `review`: each rewritten shader gives the same values as before |
| RHI-56, RHI-57, RHI-58 as `todo`, and RHI-51's text | Accepted |
| Advice on `dxcompiler.dll` in `docs/games.md` | Accepted, saying where it was measured and what nobody has checked |
| `rhi.dx12_shader_cache` | Accepted as written |

**Protected area.** The edits to `euc_rhi` in this change are approved, `Device::unfinished_frames`, `keep_destroyed`
and the internal error scope included.

**Asked for, and done in this change.**
- `save_to_disk` no longer compiles the waiting shaders, which a first launch would have waited for at its loading bar.
- Shaders are kept only when no pipeline waits, not only when none settled lately.
- The hang watchdog hears from the loop while the first pictures wait for the driver.
- The ghost bound is one for each scale; the single 0.0072 would have passed the old shader.
- Titles and lines that claimed too much were put right (POST-41, KERN-61, AUD-32, RHI-54, `docs/games.md`).

**After the runs in Wine.** The one new failure (a kept pipeline settled before it was counted) was explained and put
right, and the measured text of RHI-54, RHI-57 and RHI-58 accepted.

**`engine/ci/code-pins/allow.ron`** (protected), for this change: `Backend::Lost.2` removed, as the host is pinned inside
`Lost`; `Opening.loading` is now `Told.loading`, with the same class; `run_in_steps` and `Compiler.compile` added as
host-only. Rows added for the sound search (`open_stream`, and the host and stream in `Look` and `Found`, pinned) and for
the loading line's font (four, host-only). `pending_max` is unchanged.
