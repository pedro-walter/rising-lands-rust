# P3-HL-S07: AI clan save/load and the file wrappers (5 functions)

status: done
claimed by: local review session (2 Dec)

Addresses:

* `0x4862f5` — `fread(ai_clan_c, 0x5654, 1, file)` then returns 0. Ported as `ai::load_clan_c`.
* `0x486309` — `fwrite(ai_clan_c, 0x5654, 1, file)` then returns 0. Ported as `ai::save_clan_c`.
* `0x484de4` — `fwrite(ai_clan + 0x1f0, 0x2a0, 1, file)` then returns 0. Not ported (see Result).
* `0x458461` / `0x458476` — guest `fread`/`fwrite` wrappers on `0x4e1d1c`. Not ported (see Result).
* `0x45844c` — closes the open file (calls `0x48c80b`, still `todo`). Not ported.

## Result

Ported (2): `ai::load_clan_c` (0x4862f5) and `ai::save_clan_c` (0x486309). Both pass the difftest
(1 fixture each). Helpers `savefile::read` and `savefile::write` (Rust, not registered as ports) are
the wrappers' bodies on the verified stdio `fread`/`fwrite`; the three S06 AI file functions now call them.

Not ported, and why:
* `0x458461`, `0x458476` (guest wrappers): the difftest fails. The original leaves a stack byte at
  `0xf0ffba4` (`0x50`; the port writes `0x2c`) after the `ReadFile`. Port needs the stack residue written
  back, as in `0x4199f9`/`0x41d1d0`.
* `0x484de4`: the difftest fails. The port writes CRT state the original does not (`0x4..0xb`,
  `0x10..0x14`) and misses a read at `0x4990bb`. Not diagnosed.
* `0x45844c`: calls `0x48c80b`, which is `todo`; the difftest refuses guest calls, so it cannot be verified yet.

Lockstep: `rl-tool replay all` run after the review commits (see the review note in P3-HL-S06).
