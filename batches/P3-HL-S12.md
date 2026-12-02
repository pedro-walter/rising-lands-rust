# P3-HL-S12: record block alloc, clan head squad removal (2 functions)

status: done
claimed by: local review session (2 Dec)

Addresses:

* `0x45f32b` — allocates the five record blocks (0x10 bytes each) into `record_ptrs` and writes their sizes. `sprites::alloc_record_ptrs`. Difftest passes (9 fixtures).
* `0x483286` — takes a unit out of a clan's first squad (its head in `squad_heads`, stride 0x60); returns `0x1a1a0010` when there is no squad. `ai::squads::remove_from_clan_head`. Difftest passes (64 fixtures).

## Result

Ported (2), both passing the difftest. Not picked up: the four CRT stubs (`0x490833`, `0x490c8d`,
`0x491456`, `0x4937a5`) and `0x4934d8`/`0x49069c`. They are start-up or exit code, which `batches/P3-CRT.md`
leaves `todo` until the native entry point (P4). Also still `todo`: `0x48ac53` (COM calls, see S11).
