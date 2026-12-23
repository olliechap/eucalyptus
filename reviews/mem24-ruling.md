# MEM-24 ruling

2026-12-21. Decision Maker, ruling on Ollie's delegation, in two passes: the design and first build
(commit `2358adf`), then the fix and the protected-area review (`82de24f`). The delegation names
Opus 5.5; both passes were made by `claude-opus-5-6`, because the session could not start the named
version.

## Verdict

Accepted for `review` with the edits below, all made. As delegated protected-area reviewer
(`reviews/mem07-ruling.md` allows one), sign-off is given for `euc_memory` **on Linux only**. It may
merge with the Windows and macOS runs open, after a full `xtask ci` with Miri to completion. Only a
person, or the delegated sweep, marks it `done`, and only after MEM-23.

## Rulings

1. **The design: accepted.** Checked on Linux: with address space limited (`ulimit -v`) every small
   block takes a header and the counts stay exact; 200 forks under load gave no hang; 10,000 threads
   allocating as they ended caused no growth; eight threads racing the first use of 190 tags counted
   exactly. On a 39-bit address space 256 GiB is half of it, which the spec states.
2. **One heap a tag and no busy guard: accepted**, as a stated deviation from the WP's text.
3. **The cost: accepted, rows stated as they are.** `bench_tag_overhead` fails its limit, as it did
   before. A tag that changes on every allocation costs 27 to 29 ns a pair (9.5 before), which no
   bench showed. MEM-27 is filed for both. No budget row changes.
4. **No spans on wasm32, 32-bit and Miri: accepted.**
5. **Person checks:** Windows and macOS stay open. The code has been neither built nor run there.
6. **`libmimalloc-sys` directly, with `cty`: accepted.** No `=` pin; `engine/Cargo.toml` says a new
   version is an allocator change for review.

## Edits required (all made)

- A full span backs off. Before, each allocation from a full span walked all the thread's pages in
  it: 105 µs an allocation in the case built for it, 111 ns after.
- An alignment past 64 KiB never asks the span, with a test.
- Tests for a full span through `EucAllocator`, zeroed blocks on used memory, and more tags than
  spans; the test helper that waits for a span gives up instead of hanging.
- Doc comments on headers on small blocks and on resizes without spans.
