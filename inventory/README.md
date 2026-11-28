# Inventory

## functions.csv
One row per function Ghidra found in `RISING.EXE`. v0 comes from `tools/inventory.py` over the Ghidra C
export. Its bounds are approximate, and indirect calls are missing until P2-02 replaces it.

| column | meaning |
|---|---|
| `addr` | entry address |
| `region` | `game`, `crt` (Watcom C runtime, from `0x48d3c8`) or `thunk` (import jumps) |
| `size` | bytes up to the next function (v0: includes padding and inline data, so treat it as an upper bound) |
| `lines` | decompiled C lines (a rough measure of porting effort) |
| `level` | call-graph height: 0 = calls no game function |
| `n_callers`, `callees` | direct call graph (v0: `FUN_` calls in the decompilation only) |
| `fp` | x87 floating point seen in the decompilation |
| `imports` | Windows/DirectX functions it calls |
| `status` | `todo`, `wip`, `ported` (difftest passes), `verified` (a lockstep scenario that runs it passes), `retired` (dead code or mis-split), `n/a` |
| `batch` | batch id that owns it |
| `name` | our name (snake_case, subsystem prefix) |
| `rust` | path of the Rust fn (`economy::stock::take`) |
| `notes` | one line; v0 notes are snippets auto-extracted from `docs/re/` next to the address (rewrite them when you port) |

P2-02 adds `abi`, `indirect`, `globals_r`, `globals_w`, `subsystem`.

v0 numbers: 1,108 game functions (574 KB, ~78k decompiled lines; 443 leaves; 8 functions over 1,000
lines), 191 CRT, 46 thunks. One function failed to decompile (`0x46e44c`).

## globals.csv
Known global variables and tables. Seeded from `docs/re/`; extended by every batch. `rl-game/src/layout/`
mirrors it.
