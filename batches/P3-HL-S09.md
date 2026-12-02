# P3-HL-S09: record and block frees and allocs, trade reset (5 functions)

status: done
claimed by: local review session (2 Dec)

Addresses:

* `0x42f1e1` — allocates the occupant table (0x20000) and the flood-fill map (0x10000). `map::alloc_fill_and_occupant`.
* `0x45f352` — frees the five record blocks in `record_ptrs`. `sprites::free_record_ptrs`.
* `0x4663d6` — resets the barter slots of a clan and its partner. `trade::reset_partner`.
* `0x469ffd` — frees the blocks behind the pointers at `0x507d64`, `0x507d60`, `0x507d5c`. `map::free_507d_ptrs`.
* `0x48ea3f` — frees the block list at `0x522248`, reading each link before the free. `crt::heap::free_list`.

## Result

Ported (5). `0x42f1e1` passes the difftest (9 fixtures). The other four have no fixtures (no standard
scenario reaches them), so they are `ported` and unverified. Re-checked in this batch, all still passing:
`0x46dfa0`, `0x49144b`, `0x4846a7`, `0x48569a`, `0x48427f`, `0x484293`, `0x484dd0`, `0x4862f5`, `0x486309`.

Open names: the pointers `0x507d5c`/`0x507d60`/`0x507d64` and the list head `0x522248` are not in
`inventory/globals.csv` yet; the code uses the raw addresses and says so.
