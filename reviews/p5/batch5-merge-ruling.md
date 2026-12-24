# Batch 5: one batch of four (Decision Maker, delegated, 2026-12-23)

**Ruling: one batch.** CHAR-37, CHAR-38, CHAR-39 and CHAR-40 go as batch 5 (4 of 6), with one
full `xtask ci` at the batch head. There is no separate batch 6.

- The "Batch" section of `reviews/p5/char23-colour-ruling.md` is withdrawn. It assumed a batch 5
  gate at 8cda43820 that had not started (the gate then running was batch 4's, at 12cea0805).
- No batch 5 gate had started, so adding commits throws nothing away; four WPs is within the
  limit of six, and the batching rule holds (one PR, one commit per WP, a merge commit, fixes as
  follow-up commits). It saves one 3 to 4 hour gate.
- All four touch only `euc_char_render` and its docs, and each passed its suite, clippy, fmt,
  check-plan, check-settings and the web-profile tests.
- The gate starts after batch 4's gate finishes and batch 4 merges; `xtask web-storage` and the
  split proof run on the head alongside it. A failure is fixed by follow-up commits on the same
  branch and one rerun at the head; the batch is not split.

**Golden approved** into `goldens`: `character_color_mapped.png` (CHAR-39's person check,
delegated) shows a checker on the left part and an emissive pattern over dim grey on the right.
The left part's metal-rough split is too subtle to judge at 96 px; `tests/part_maps.rs` checks
those channels numerically to 2e-3, which is enough.
