# P3-HL-S06: file-read/write wrappers and frees (5 functions)

status: done
claimed by: P3-HL-S06 session

Addresses:

* `0x45a5f8` — frees the objective graphics block at `0x4e1d9c` if non-null.
* `0x46d6c2` — frees the players table and its saved copy (tail `jmp` into `memory_free_locked`).
* `0x48427f` — `fread(ai_clan, 0x1f0, 1, file)` then returns 0.
* `0x484293` — `fwrite(ai_clan, 0x1f0, 1, file)` then returns 0.
* `0x484dd0` — `fread(ai_clan + 0x1f0, 0x2a0, 1, file)` then returns 0.

## Read

* `docs/PORTING_GUIDE.md`
* `rl-tool slice` for the five addresses and their callees.

## Result

Ported (5): `campaign::free_objective_gfx` (0x45a5f8), `players::free_players` (0x46d6c2),
`ai::load_clans` (0x48427f), `ai::save_clans` (0x484293), `ai::load_clans_tail` (0x484dd0).

Verified: `cargo test --workspace`, clippy and fmt green; `rl-tool replay all` — all 9 scenarios
lockstep-identical with every port on.

Not verified (difftest): none of the five is reached by a standard scenario (shutdown frees and the
AI clan save/load path), so capture wrote no fixtures. Rows are `ported` with an `unverified` note.
`free_players` has a FlatBackend unit test; the three AI wrappers call the not-yet-ported `fread`/
`fwrite` game wrappers (0x458461 / 0x458476) via `ctx.call`.

Globals: added `objective_gfx` (0x4e1d9c) to layout/objectives.rs and globals.csv. No callee left
todo beyond the two file wrappers above (their own batch).