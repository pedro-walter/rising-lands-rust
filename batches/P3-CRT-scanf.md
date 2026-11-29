# P3-CRT-scanf: scanf engine

* status: review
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
`0x48c41c` (game region, P3-012; but see Result); the float conversion `0x4901f5`/`0x490208` (x87, called through
the guest).

## Do
* Port each function above in `rl-game/src/crt/scanf.rs` with the exact ABI, widths, flags and
  side-effect order of the disassembly.
* Difftest each, `replay all` identical.

## Done when
Every function above is ported and difftested (or `unverified: <why>`), lockstep replay identical.

## Result
16 functions in `rl-game/src/crt/scanf.rs` (`crt_scanf_*` in the CSV). Verified (difftest 64/64 each,
`replay all` identical on all 8 scenarios): `0x48d942` engine, `0x48d933` getc, `0x48d93a` ungetc,
`0x48db89` parse_spec, `0x48e327` conv_int, `0x48e517` digit_value, `0x48e53e` getc_counted, plus the
`sscanf` string-stream callbacks `0x48c3c8`/`0x48c3f1`, taken from open P3-012 because the difftest
cannot run guest callbacks (noted in `P3-012.md`).

`ported`, unverified (no scenario reaches them: the game scans integers only), covered by unit tests:
`0x48dc7e` skip_space, `0x48dcbd` %c, `0x48dd52` %s, `0x48de75` %n, `0x48ded3` build_set, `0x48df16` %[,
`0x48e010` float (calls the guest strtod hook `*0x4993d0` and `0x490208` double-to-float).

Notes: new `Ctx::with_stack` reserves guest stack for locals that guest callees see (the %[ set, the
float text buffer). Watcom quirks kept: %[ has no ranges; %s's count includes skipped white space;
`%hf` is 16.16 fixed point, computed in the engine; flag 0x80 (`:` in integers) is never set.
Still open: `0x48c3f5` vsscanf / `0x48c41c` sscanf (P3-012), `0x48c3b0` memset wrapper (guest call from
build_set), the far-pointer (`F`) segment half is ignored.
