# P3-CRT: C runtime equivalents

* status: claimed
* claimed by: agent (branch batch/P3-CRT)
* depends on: P2-07

## Read
`docs/PORTING_GUIDE.md`. Rows with `region = crt` in `inventory/functions.csv` (191 functions from
`0x48d3c8`; 36 are called directly by game code in the v0 scan).

## Do
* Identify each CRT routine the game reaches (Watcom 10.x/11 libc: `memcpy`, `memset`, `strcpy`, `strlen`,
  `sprintf`, `atoi`, `strtol`, `malloc`/`free` (the guest heap), `fopen`/`fread`/`fseek`, `rand`/`srand`
  (if used besides the game RNG), `__CHP` and other x87 helpers, `__I8D`/`__U8D` 64-bit division). Name
  them in the CSV.
* Write `#[port]` equivalents in `rl-game/src/crt/` on top of `rl-host` (files, heap). **Output must match
  byte for byte**: `sprintf` with Watcom's `%d %u %x %s %c %f %ld` behaviour, padding and precision,
  because the game builds UI text with it.
* Routines that only the start-up code uses (environment, TLS, console, exception setup) are `retired`
  once the native entry point exists (P4). Leave them `todo` with a note until then.

## Done when
Every CRT routine reached in the scenarios is ported and difftested.

## Result
