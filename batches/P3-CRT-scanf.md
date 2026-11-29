# P3-CRT-scanf: scanf engine

* status: claimed
* claimed by: agent (branch batch/P3-CRT-scanf)
* depends on: P3-CRT
* model: opus

## Read
`docs/PORTING_GUIDE.md`, `batches/P3-CRT.md` (Result). `rl-tool slice` of the functions below.

## Scope
The Watcom scanf engine `0x48d942` and the CRT routines it reaches:
`0x48d933` (get char through the stream), `0x48d93a` (unget through the stream), `0x48db89`
(format spec parse), `0x48dc7e` (skip white space), `0x48dcbd` (`%c`), `0x48dd52` (`%s`),
`0x48de75` (`%n`), `0x48ded3` (`[...]` set build), `0x48df16` (`%[`), `0x48e010` (float),
`0x48e327` (integer), `0x48e517` (digit value), `0x48e53e` (counted get).

Out of scope: the string stream callbacks and `sscanf` wrappers `0x48c3c8`, `0x48c3f1`, `0x48c3f5`,
`0x48c41c` (game region, P3-012); the float conversion `0x4901f5`/`0x490208` (x87, called through
the guest).

## Do
* Port each function above in `rl-game/src/crt/scanf.rs` with the exact ABI, widths, flags and
  side-effect order of the disassembly.
* Difftest each, `replay all` identical.

## Done when
Every function above is ported and difftested (or `unverified: <why>`), lockstep replay identical.

## Result
