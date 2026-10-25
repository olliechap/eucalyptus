# RHI conformance suite findings

The conformance suite in `engine/crates/rendering/euc_rhi/tests/cts/` was written from the crate's public API (its doc comments and signatures) and the [module spec](../rhi.md), without the backend source. This page lists where the crate broke its own documentation. The first five were found while writing the suite; F7 to F9 came from its review. Each was fixed in RHI-09 of the [build spec](../../../build/rendering/rhi.md). Its test fails on the code before the fix and passes after.

| # | Finding | Fix | Test |
|---|---|---|---|
| F1 | `clear_buffer` and `copy_buffer` passed unaligned, out-of-range or wrong-usage ranges to `wgpu`. `wgpu` rejected the whole command buffer, so the submit's valid commands and pending uploads were lost. | Each range is checked, logged as `EncoderState` and the command skipped. | `commands::bad_buffer_copies_are_skipped_and_the_rest_of_the_submit_runs` |
| F2 | `TextureData::to_u32` returned `None` for `R16Uint`, though its doc says "Unsigned-integer texels". | It widens the 16-bit texels. | `readback::r16_uint_reads_back_as_u32` |
| F3 | A `MemoryLocation::Readback` buffer could not be read back. `read_buffer` required `COPY_SRC`, and such a buffer is refused `COPY_SRC`. | `read_buffer` and `read_buffer_async` map it in place. | `readback::readback_memory_buffers_read_back` |
| F4 | The `rhi.validate` default: the settings file says `default: false`, its help text says it is on in debug builds, and the code turns it on in debug. | `RhiSettings::validate` now documents the debug and release defaults. Behaviour is unchanged. | (none) |
| F5 | `resolve_timestamps` from a `first` that is not a multiple of 32 broke `wgpu`'s 256-byte resolve alignment, and the submit was lost. The post, environment, VFX and pass-timer timings resolve from such slots. | The resolve goes to a per-pool scratch buffer, and the values are copied into place. | `timestamps::resolves_from_any_first_slot_land_in_place` |
| F6 | A second destroy logs `InvalidHandle` for buffers and textures, but nothing for other handle kinds. | Not changed, because the API promises neither behaviour. Follow-up: RHI-24. | (the suite checks only that it does no harm) |
| F7 | Reading a `Readback` buffer in place at a 4-byte offset that is not 8-aligned failed. `wgpu` maps only at 8-byte alignment. | The map is rounded out to 8 bytes and the result sliced. | `readback::readback_memory_reads_at_any_four_byte_offset` |
| F8 | A `Readback` dropped before it was taken left a buffer read in place mapped, so the next submit that wrote the buffer failed. | Dropping an untaken `Readback` unmaps the buffer. | `readback::a_dropped_readback_leaves_the_buffer_usable` |
| F9 | `wgpu` refuses every `copy_buffer` within one buffer, not only overlapping ones. | Same-buffer copies are refused as `EncoderState`; the doc says the buffers must be different. | `commands::copies_within_one_buffer_are_refused` |
