# P3-CRT: C runtime equivalents

* status: review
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
Partial (7 of the 36 routines game code calls directly). Ported in `rl-game/src/crt/string.rs`, all
difftested (atoi 18/18, the rest 64/64 or all captured) and lockstep `replay all` identical:
`0x48d446` atoi, `0x48d4c0` strcmp, `0x48d561` stricmp, `0x48d5a8` strncpy (1 fixture only),
`0x48d890` memset core, `0x48d8c7` its dword fill, `0x48e940` tolower. The class table is the guest one
at `0x495a24` (index c+1). Not `sprintf`: it is not in this region (the game-region caller `0x48c3f5`
feeds `0x48d942`, which is the **scanf** engine, not printf).

Left `todo`, by kind:
* scanf engine `0x48d942` and helpers (`0x48db89`..`0x48e327`, `0x48e010` float parse): reached (64
  calls), calls through function pointers and x87; a large port, best its own batch.
* x87 helpers (`0x48d5ce`, `0x48fee7`, `0x48ff4a`, `0x4914c8`, `0x491494`...): arguments in FPU
  registers, which `#[port]` cannot express yet.
* Start-up/handle/heap/error code (`0x48e685`, `0x48e694`, `0x48e788`, `0x48e94e`, `0x48ea*`,
  `0x48eb82`, `0x48ebf6`..`0x48efe8`, `0x48fb01`..`0x48fdea`, `0x48d5fd`, `0x48d699`, `0x48d7f4`,
  `0x48d6fe`): internal state or imports (GetFileType, CloseHandle); retire at P4.
* Everything not directly called by game code (about 235 rows): internal to the above.
