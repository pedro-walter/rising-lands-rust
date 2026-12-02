# P3-HL-S08: projectile table alloc/free, map fill free, _amblksiz (4 functions)

status: done
claimed by: local review session (2 Dec)

Addresses:

* `0x46dfa0` — allocates the projectile table (0x15e0 bytes) into `projectiles_ptr`. Ported as `projectiles::alloc_table`.
* `0x46dfb0` — frees the projectile table. Ported as `projectiles::free_table`.
* `0x42f200` — frees the flood-fill map, then the tile occupant table. Ported as `map::free_fill_and_occupant`.
* `0x49144b` — sets `_amblksiz` to 0x8000. Ported as `crt::heap::set_amblksiz`.

## Result

Ported (4). `alloc_table` and `set_amblksiz` pass the difftest (9 fixtures each). `free_table` and
`free_fill_and_occupant` have no fixtures (no scenario reaches the shutdown frees), so they are
unverified. Also re-run in this batch, all still pass: `0x4846a7`, `0x48569a`, `0x48427f`, `0x484293`,
`0x484dd0`, `0x4862f5`, `0x486309` (see P3-HL-S06 and P3-HL-S07).

Skipped: `0x4937a5` (`xor eax, eax; ret`), its name is not yet known.
