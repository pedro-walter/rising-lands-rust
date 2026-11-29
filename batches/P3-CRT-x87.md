# P3-CRT-x87: x87 helpers

* status: review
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
**`#[port]` and x87 state.** New `abi` items `st0`..`st7` (types `F80` exact or `f64`): inputs are
read and popped by the wrapper, outputs pushed (highest first), each set `st0..st(k-1)`; existing
forms parse as before (parser unit tests in `rl-port-macros`). `Ctx::fpu` / `set_fpu` (new
`Backend::fpu` / `set_fpu`) give the whole state (`rl_mem::x87::Fpu`) for anything else. New
`rl_mem::x87`: the register stack and softfloat-exact `add`/`sub`/`mul`/`sqrt`/`compare`/`to_f64_mode`
rounded under the control word (matches IEEE doubles bit for bit at PC=53 over 4,000 samples).
Capture now records the FPU at entry and return (fixture version 2; version 1 still reads), and the
difftest compares control word, status word (TOP, C0-C3), tags and every valid register: it could not
compare FPU state before.

**Ported** (`rl-game/src/crt/x87.rs`, `crt_*` in the CSV). Verified (difftest 64/64 each with FPU
state, `replay all` 8/8 identical): `0x48d5ce` acos, `0x48fee7` fpatan, `0x48ff4a` sqrt_checked.
`ported`, unverified (no scenario reaches them; unit tests only): `0x4914c8` math_error (no math
error is raised), `0x491494` soft_fpatan (`0x49946c` bit 0 is always clear).

**Surprises.** The game runs with CW `0x127f` (53-bit, nearest). Unicorn's `fpatan` is the host's
`f64` `atan2` on the operands rounded to double, so the port calls `f64::atan2` too (bit-exact with
Unicorn on the same libm, not with a real FPU). The pi/2 constant at `0x499048` is the double value.
Unicorn's `fsqrt` of -0 sets C2; ported. Unicorn's reset leaves CW = 0 with 64-bit rounding, so
`write_fpu` writes CW only when it changed. `sqrt_checked`'s error path reads stale stack (the upper
word of the error kind), kept.

**Left `todo`:** `0x492240` + `0x492c3b` (software arctangent, ~1.7 KB, unreachable while the flag
is clear) and `0x492440` / `0x49244a` (math-error dispatch, error code): called through `ctx.call`.
