# P3-HL-S06: file-read/write wrappers and frees (5 functions)

status: claimed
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

(filled in on completion)