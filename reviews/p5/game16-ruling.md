# GAME-16 scope and save format ruling (Decision Maker, delegated, 2026-12-18)

Ollie is away; decisions that would go to him go to a Decision Maker subagent (Opus 5.5, high
effort) under the project's standing instructions.

1. **Scope.** GAME-16 is: (a) SAVE_FORMAT 2 with a compressed payload; (b) a migration corpus with
   a guard test; (c) a round-trip property test; (d) a streaming stress test. Two new P5 WPs are filed:
   - "Background saves": the snapshot in one sync point of 2 ms or less, encoding, compressing and
     writing on a job, compressed in-memory deltas for cells not loaded since the last save,
     `bench_save_snapshot`, and the timing half of the spec's Save stress row ("no hitch > 2 ms").
   - "Reflect-binary save payload": per-section compression as the spec's `.msav` line describes;
     a schema change with its own person check.
   GAME-16's stress gate checks correctness only.
2. **SAVE_FORMAT 2 is approved, as chunked frames.** `euc_compress` refuses frames with a window
   over 128 KiB (`MAX_WINDOW_LOG = 17`), so the JSON is stored as independent zstd frames over fixed
   64 KiB chunks, as `.mpak` does; `euc_compress` is not widened. Conditions:
   - Layout: the existing header, then the decoded length (u64), then a stored-length table, then
     the frames, then blake3 over every byte before it. The hash is checked before decompressing.
   - Every chunk decodes to exactly 64 KiB except the last, and the chunks add up to the stated
     decoded length; anything else is Corrupt.
   - Level 3. Decoded-size cap 256 MiB, checked before allocating; a larger claim is Corrupt.
   - Format 1 keeps loading; no shipping code writes it. The corpus generator builds format-1 bytes
     by hand. `SAVE_SCHEMA` stays 4.
   - The `.msav` fuzz target in `tests/fuzz.rs` covers format 2: bad tables, size claims too large
     or too small, frames cut short.
   - `euc_compress` joins `euc_gameplay` (L0 under L4; `layers.ron` unchanged). The `save.rs`
     module doc, the spec's Implementation status and "Still to do", and `progress.md` are updated.
   - Person check "Save format and migration changes" (Human review required): met by this
     delegated ruling.
3. **Other points.**
   - One compressed payload rather than zstd per section is a recorded deviation; per-section
     compression comes with the binary-payload WP.
   - There are no releases yet, so hand-written payloads start the corpus. Each future rise in
     `SAVE_SCHEMA` or `SAVE_FORMAT` adds a file written by the build that made it; the guard test
     enforces this.
   - The stress test and the cell part of the round trip need the `world` feature and go in
     `tests/save_cells.rs`, which the existing pre-merge step runs, so `engine/ci/pre-merge.ron`
     is unchanged. The rest of the property test is an ordinary test file.
   - Every load in the stress test is into a fresh world and partition (GAME-45).
