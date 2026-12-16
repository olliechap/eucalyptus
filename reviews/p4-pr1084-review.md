# PR 1084 (REND-56): review (2026-12-15)

Ollie's review of 2026-12-15, as given in the project chat; the file was named but not checked
in, so this is that text, kept verbatim.

Changes requested. The euc_rhi design matches the ruling, and the base bench drops from 222..232
to 175..185. Before merge:

- Run the gate. Full ci never ran on this head.
- check-code-pins will fail on PassExecutor. Drop PassRecord.executor and add one pending row; a
  cap of 195 is approved for that row only.
- Close the ruling gaps: add into_owned; readback sync_maps and take_chunks still allocate;
  complete the alloc tests; make the CTS test check owned labels too; add --release runs and
  limits; add the rhi.md sketch and grep; fix the build spec (the ruling has nine conditions, not
  seven).
- The release benches may split out to a new REND-57.
- The wgpu 31 upgrade (RHI-42) lands first. It adds one allocation to submit, so REND-56 should
  rebase onto it and re-measure.
