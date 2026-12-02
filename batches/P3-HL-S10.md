# P3-HL-S10: players table alloc, two single-block frees (3 functions)

status: done
claimed by: local review session (2 Dec)

Addresses:

* `0x46d6a3` — allocates the live and saved player tables (0x64 bytes each). `players::alloc_players`.
* `0x48c18d` — frees the handle at `0x52222c` through `free_global` if it is set. `crt::io::free_slot_52222c`.
* `0x48d699` — frees the block at `0x522234` (if any) and clears `0x522234` and `0x522238`. `crt::heap::free_single_head`.

## Result

Ported (3). All three pass the difftest (9 fixtures each). Not ported from this range: `0x489f76`
(uses `sound_music_channel+0x2c`, not yet named) and `0x4937a5` (returns 0; the name is not known yet).
Re-checked in this batch, still passing: all the S06 to S09 functions that have fixtures.
