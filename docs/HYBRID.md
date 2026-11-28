# Hybrid function replacement (P2-01)

Evidence for the design in `docs/ARCHITECTURE.md` §“How a ported function runs”. All
numbers are from the reference PT-BR `RISING.EXE`, Unicorn 2.1.5, `cargo test --release
-p rl-hybrid --lib spike -- --include-ignored --nocapture` on this machine (release
profile; timings are indicative, not contractual). The synthetic guest programs and
experiments live in `crates/rl-hybrid/src/spike.rs`; they run against the tiny PE built
by `machine::testing::machine`, so they need no game data.

## 1. Replacing a function

A `UC_HOOK_CODE` at the entry fires **before** the first instruction of the guest
function and can read the incoming registers and stack arguments. Two ways to return:

1. **Rewrite EIP from the hook** — read `[ESP]`, set EAX and the other outputs, advance
   ESP past the return address and stack arguments, then `uc.set_pc(ret)`.
   This works: `hook_with_set_pc_only` gets `EAX=99` into the caller with the original
   body not executed. `uc.emu_stop()` inside the hook stops after the hook (`eip` is
   the new PC); restarting `emu_start` at that PC completes the call
   (`hook_with_set_pc_and_stop`).
2. **Patch the entry to `ret` / `ret N`** — install the hook, then overwrite the
   function's first byte(s) with `c3` or `c2 imm16`. The hook sets the outputs and the
   patched instruction performs the return, including the stack-argument pop. No EIP
   or ESP manipulation in the hook (`hook_plus_patch_to_ret`,
   `hook_plus_patch_to_ret_n`: two stack args, `ret 8`, ESP restored exactly). This is
   the mechanism used by the RNG replacement below.

**Cache rule:** Unicorn keeps already-translated blocks when hooks are added or guest
code is written with `mem_write`; neither a newly added hook nor a patch takes effect
until `uc.ctl_remove_cache(start, end)`. Without the flush the hook did not fire at all
and the original function ran unchanged; with it, all experiments below behave as
described. `Machine::new` installs replacements before the first `emu_start`, so the
normal path never needs a mid-run flush.

Costs (20,000 calls per run, release):

| path | ns/call |
| --- | --- |
| original guest leaf (`inc eax; ret`) | 84–96 |
| hook + entry patched to `ret` | 70–72 |
| hook + `set_pc(ret)` (manual stack pop) | 199 |

`hook+ret` is slightly faster than the original leaf here because the original body
does a memory write and an increment that the replacement does not. The `set_pc` path
is about 2.5–3x the original because of the extra register writes and redirect. Both
are far cheaper than a nested import stub (~2.8 µs, below).

## 2. Nested guest calls

`uc.emu_start()` on the same `Uc`, called **from inside a code hook**, works and
returns normally:

* `nested_guest_calls_and_imports`: the hook calls a guest leaf (`EAX=1`) and a guest
  function that reaches the `GetVersion` import stub (`EAX=0xc0000a04`, no pending
  action, `api_counts["GetVersion"] == 1`), then the outer guest caller resumes at its
  own return address (`0x401005`) with the result stored in memory.
* `nested_call_can_hit_another_native_hook`: the nested target is itself a patched
  native hook; its `EAX=0x55` survives into the outer caller.
* The nested call must push its sentinel return address **below** the outer call frame
  and restore ESP afterwards; clobbering the outer frame made the outer `ret` jump to
  address 0. This is a hook-authoring rule, not an Unicorn limitation.
* `nested_million` (ignored by default, run in release): 10^6 iterations of
  native hook → guest function → import stub → return, **2757–2758 ns/call**, no
  failed nested starts, all `GetVersion` calls accounted for.

Conclusion: nested `emu_start` is safe on Unicorn 2.1.5. P3 is **not** forced into a
strictly bottom-up order by the emulator: native code may call unported guest
functions, including ones that reach import stubs or other native hooks. Bottom-up
remains useful for difftest and for keeping stack/flag effects easy to audit; indirect
call clusters do not have to be ported as a unit merely because of nesting.

## 3. Watcom conventions in this exe

Surveyed 30 game functions from `inventory/functions.csv` (small leaves through
`0x43b30b` and `0x459454`) against the PE: prologue/epilogue register saves, every
`ret` instruction, output writes, and a scan of all `call` sites in `0x401000..0x494000`.
The per-function data is not copied here; only the aggregate, so no disassembly is
committed.

* Arguments follow the documented Watcom order: EAX, EDX, EBX, ECX, then dwords on
  the stack. 13/30 functions use callee-pop `ret N`, with N = 4, 8, 12, 16 or 20 bytes.
  Some have **different N on different exit paths** (`0x492525`: 8/12; `0x43b30b`:
  4/12/16; `0x459454`: 8/16), so P2-02's ABI table must record the pop per native
  branch, not per function.
* 24/30 write EAX as their return value; EDX is an additional output in 5/30 (the
  `CONCAT44(edx, eax)` 64-bit/split results in the decompilation); the rest are void.
  No sampled function returns its value in another GP register.
* All GP registers that are pushed (EAX, EDX, EBX, ECX, ESI, EDI, EBP) are restored on
  the normal return path (`pop` or `leave`); exceptions to “callee saves everything
  but the outputs” were not found in the sample. The RNG at `0x4704dc` saves EBX, ECX
  and EDX around its divisions and returns EAX.
* No callee communicates a return value in CF/ZF: of 3678 conditional flag consumers
  within five instructions after a call, every reachable one has a flag-setting
  instruction (`cmp`/`test`/`sahf`, …) between the call and the consumer. The seven
  apparent exceptions are three branches skipped by an unconditional `jmp`, two
  pairs of identical conditional/unconditional targets, and two
  `fcompp`/`fnstsw`/`sahf` sequences. Spot
  check: at `0x4017bf` the `jne` at `0x4017c6` is preceded by `cmp`.

## 4. Minimal replacement shipped here

The `native-rng` feature of `rl-hybrid` replaces `0x4704dc` with `rl_game::rng` (a new
module with no Unicorn dependency). `Machine::new` calls `spike::install_rng` when the
feature is on; the hook computes the new seed and EAX, writes EAX, the seed at
`0x497164` and the status flags, and the entry byte is patched to `ret`. Because the
original preserves EDX/ECX/EBX, no stack or register shuffle is needed. The feature is
off by default, so `original` profiles stay byte-identical.

Verification: the five-value sequence from seed 1 and 12 boundary seeds (including
`0`, `0x1f31d`, `0x7fffffff`, `0x80000000`, `0xffff_ffff`) match the guest function
exactly, including EAX and the preserved EDX. EFLAGS was also compared: the guest's
`test` path (`0x2`, `0x6`) and its `add` path (`0x6`, `0x17`, `0x13`) are reproduced by
`flags_test` / `flags_adjusted` and masked into the incoming EFLAGS.
`installed_rng_hook_advances_the_seed_and_flags` checks the installed hook end to end.
