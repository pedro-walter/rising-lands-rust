# P3-CRT-x87: x87 helpers

* status: claimed
* claimed by: agent (branch batch/P3-CRT-x87)
* depends on: P3-CRT
* model: opus

## Read
`docs/PORTING_GUIDE.md`, `batches/P3-CRT.md` (Result), `docs/HYBRID.md` §3, `crates/rl-port-macros`.
`rl-tool slice` of the functions below.

## Scope
1. Teach `#[port]` to take and return x87 stack values (and let ports read and write the FPU state);
   capture and difftest compare the FPU (control word, status word with TOP, tags, registers).
2. Port the x87 helpers `0x48d5ce`, `0x48fee7`, `0x48ff4a`, `0x4914c8`, `0x491494`.

Callees reached from them, not yet ported: `0x492240` and `0x492c3b` (software arctangent, used only
when `0x49946c` bit 0 is set), `0x492440` / `0x49244a` (math-error dispatch: error code, retires at P4).

Out of scope: start-up, handle, heap and error code (P4).

## Done when
Every function above is ported and difftested (or `unverified: <why>`), lockstep replay identical.

## Result
