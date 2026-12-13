# Hybrid function replacement (P2-01)

Evidence for the design in `docs/ARCHITECTURE.md` §“How a ported function runs”. Reference PT-BR
`RISING.EXE`, Unicorn 2.1.5. The experiments live in `crates/rl-hybrid/src/spike.rs` and run against
the tiny PE built by `machine::testing::machine` (no game data) unless marked “real exe”, which need
`RL_INSTALL`. Timings: `cargo test --release -p rl-hybrid --lib spike -- --include-ignored --nocapture
--test-threads=1`, three runs on one machine; indicative only. Revised after the review of PR #4: §2
and §3 of the first version were wrong in several places, and the RNG hook could run twice.

## 1. Replacing a function

A `UC_HOOK_CODE` at the entry fires **before** the first instruction and can read the incoming
registers and stack. Two ways to return:

1. **Return from the hook**: set the outputs, pop the return address (and `N` argument bytes), then
   `uc.set_pc(ret)` (`hook_with_set_pc_only`, `hook_with_set_pc_and_stop`). The original bytes stay.
2. **Patch the entry to `ret` / `ret N`**: the hook only sets outputs and the patched instruction
   returns (`hook_plus_patch_to_ret`, `hook_plus_patch_to_ret_n`).

**Cache rule:** hooks added or code written after a block was translated have no effect until
`uc.ctl_remove_cache(start, end)`. Installing before the first `emu_start` avoids it.

| path (release, ns/call) | run 1 | run 2 | run 3 |
| --- | --- | --- | --- |
| synthetic leaf `inc eax; ret`, original | 61 | 57 | 57 |
| same, hook + entry patched to `ret` | 77 | 78 | 77 |
| same, hook + `set_pc` | 193 | 189 | 180 |
| real exe `0x4704dc`, original (`rng_costs_on_the_real_exe`) | 231 | 221 | 219 |
| real exe `0x4704dc`, `install_rng` (hook + `set_pc`) | 248 | 241 | 242 |

The first version said hook + `ret` was faster than the original; it is 10–20 ns slower. `set_pc`
costs about 110 ns more than a patched `ret`. For the RNG the replacement is ~10% slower than the
original; per-call cost only matters for functions called millions of times per frame.

**Which one:** `install_rng` returns from the hook (`set_pc`). With a patched `ret`, anything that
stops the CPU after the hook but before the `ret` makes the hook run again on resume. Under
`step(50)`, 3,000,000 calls ran a patched-`ret` hook 3,005,386–3,005,739 times
(`patched_ret_hook_reruns_under_short_slices`). The `set_pc` hook never ran twice. P2-03 should use
`set_pc` unless a function is hot enough that 110 ns matters and the stop-free condition below holds.

### Time slices and hooks do not mix

`Machine::step(slice_us)` with `slice_us != 0` sets a Unicorn timeout. In Unicorn 2.1.5:

* the timeout can stop the CPU between a hook and its instruction (the double run above);
* `helper_uc_tracecode` (uc.c) returns **without calling any code hook** if a stop request is already
  pending when the instruction is reached, and the instruction then runs. A skipped hook means the
  original body runs (with `set_pc`, original bytes kept) or the call is lost (with a patched `ret`);
* with `set_pc` hooks under `step(50)`, nearly all later hooks were skipped (2,993,945–2,998,656 of
  3,000,000) and one run in three never finished (`set_pc_hook_under_short_slices`, ignored, may
  hang). It looks like a race between `set_pc`'s quit request and the timeout thread.

The game always calls `step(0)` (no timeout; stops only on yields), so none of this happens in play.
Since this fix, `Machine::step` returns an error for `slice_us != 0` once a native hook is installed
(`State::native_hooks`). Install every native hook with `native::add_native_hook`, which sets the flag
(and flushes the translation cache at the address); a hook added with a bare `add_code_hook` would
leave time slices enabled. Rule for P2-03: never time-slice a machine with native hooks, and write hooks so that a stop right after the hook is harmless (ports now stop the CPU and run outside the hook, §2).
The same skip can drop an import-stub call under a timeout; the stubs' `last_hooked`/`skip_once`
guard only covers the stop-after-hook case.

## 2. Nested guest calls

A nested `uc.emu_start` from inside a code hook works (the inner call has its own `until`, and the
outer timeout is not reset), but not to 64 levels: Unicorn 2.1.5 has `jmp_bufs[64]` and raises the
nesting level a second time while translating (translate-all.c), so it overruns them. 62 nested
`call_guest` levels worked; the 64th `emu_start` crashed the process (SIGSEGV). `call_guest` tracks the
depth in `State::nested_depth` and returns `NestedError::TooDeep` past `MAX_NESTED` = 60
(`call_guest_nests_up_to_the_limit`, `call_guest_refuses_to_nest_past_the_limit`). Use `native::call_guest(uc, target, args)`:
it pushes the arguments and `NESTED_RET` below the current ESP (clobbering the outer frame made the
outer `ret` jump to 0), runs the callee, restores ESP, and returns EAX. Measured: native hook → guest
→ `GetVersion` stub → return, 10^6 times, 2,715–2,890 ns/call (`nested_million`); a nested call may
reach another native hook (`nested_call_can_hit_another_native_hook`).

**Ports run after the CPU stops, not inside the hook (P3-C3).** A nested `emu_start` from inside a
code hook can fill Unicorn's code buffer (32 MiB). The flush that follows (`tb_gen_code` →
`tb_flush`) frees every translated block, including the one whose `helper_uc_tracecode` called the
hook; when the hook returns, the host jumps into freed code and crashes (SIGSEGV, `rip` in zeroed JIT
code, host stack full of guest data). Seen in `m01-5min` at frame 4330: one flush, from
`draw_frame` → `game_frame` → `draw_map_objects` → `call_guest`. A bigger buffer only moves the crash.
So the hook a port installs (`native::request_port`) only records the port in `State::pending_port`
and calls `emu_stop`, which takes effect before the instruction (`check_exit_request` after the code
hook). Whoever started the CPU runs it with `native::run_pending_port` and starts again at EIP:
`Machine::step`, `call_guest` (through `native::emu_run`) and `debug::call_guest`. No translated
block is live while native code runs, and every `emu_start` is a top-level one, so `MAX_NESTED` now
only bounds Rust recursion. A raw `emu_start` on a machine with ports must go through `emu_run`, or
the ports it meets do not run. Hooks added with a bare `add_native_hook` closure (the spikes) still
run inside the block.

**A bare nested `emu_start` returning Ok does not mean the callee finished.** It also returns Ok when:

1. **The callee reaches a yielding import.** These stop the CPU and leave an action for the driver in
   `Machine::step`: `PeekMessageA`, `GetMessageA`, `GetAsyncKeyState` returning non-zero (win32.rs
   `call_import`), `ExitProcess`/`ExitThread`, window-procedure callbacks from `CreateWindowExA`,
   `DispatchMessageA` and `SendMessageA`, and DirectPlay callbacks (`DirectPlayEnumerate`,
   `EnumSessions`, `EnumPlayers`). EIP stays at the stub, `pending` is set and the callee is half run.
   The driver cannot finish it, because the native hook that started it is still on the host stack.
   (`nested_call_to_a_yielding_import_is_reported`, for `PeekMessageA` and `ExitProcess`.)
2. **The outer time slice expires during the callee** (tests only, since the game runs `step(0)`). A
   30M-iteration callee under `step(1000)` was cut off after 0.06–0.2M iterations and returned Ok
   (`nested_call_survives_the_outer_time_slice`).

`call_guest` checks EIP == `NESTED_RET` and `pending` and returns `NestedError::{Yielded, Interrupted,
Fault}`; all three leave a half-run callee. Resuming an interrupted callee was not attempted because of
the hook-skip problem in §1.

**Every `call_guest` failure is fatal, whatever the hook does.** The first one is recorded in
`State::nested_failure` (sticky): enclosing `call_guest`s return `NestedError::Poisoned`, and
`Machine::step` returns an error before acting on any pending action, now and on every later call.
Without this, a hook that ignored the error let the guest run on, and a hook that called `emu_stop`
let the driver act on the callee's leftover action and resume it half-run
(`ignored_nested_failure_stops_the_machine`,
`stopped_after_a_yielded_nested_call_the_driver_does_not_resume`).

**What this means for P3 ordering and the planner:**

* (A `resumable` port is free of this rule: §7.)
* Native code may call a guest function only if that function **cannot reach a yielding import or a
  guest callback**, directly or through any callee, including indirect calls. That rules out the main
  loop, menus, movie playback, “wait for a key” loops, window and network setup, and anything that
  calls them.
* So `plan_batches.py --any-order` is valid only once the planner knows, from P2-02's call graph with
  indirect edges, which functions may yield; those functions, and every function that can reach them,
  stay bottom-up (all callees native first) or are ported **together with** the yielding path as a
  unit, after the driver itself (the message pump) is native. A function with an unresolved indirect
  call counts as “may yield”.
* Everything else can be ported top-down through `call_guest`, at ~2.8 µs per guest call.

**DirectPlay enumerations from native code (P-YIELD).** `rl_game::multiplayer::dplay_calls`
(`enumerate`, `enum_sessions`, `enum_players`) does what the COM stub and the driver do: the list
comes from `Services::dplay`, the records are allocated and written as the stub writes them, each
callback is called with `Ctx::call`, the records are freed. The stub path takes one `Machine::step`
per callback plus one to resume after the stub; decision 2(i) keeps those step numbers: the helper
adds them to `Services::skipped_steps` (`State::skipped_steps` in the machine), which
`lockstep::before_step` (and `note_command`) add to the lockstep step counter, and `end_frame`
drops, as the count starts again there.

The full plan, phases and open items: docs/YIELD_PLAN.md.

## 3. Watcom conventions in this exe

Static survey: `python3 tools/abi_survey.py "$RL_INSTALL/RISING.EXE" inventory/functions.csv`
(capstone; prints counts and one line per function, no disassembly). It decodes every inventory
function by recursive descent inside its bounds; 91 of the 1,108 game functions have an indirect jump
and are decoded incompletely. Dynamic check: `abi_registers_on_the_real_exe` (ignored, real exe) runs
the same sample with all registers and six stack arguments set to distinct pointers, then to small
integers, and reports ESP change and changed registers. 17 of 32 returned for at least one input set;
the rest faulted on the made-up inputs.

Whole program (1,108 game functions, 5,173 direct call sites in game code):

* **`ret N`:** 32 game functions pop stack arguments (N = 4 ×18, 8 ×5, 12 ×2, 16 ×3, 20 ×3, 24 ×1). **No
  function has more than one `ret` immediate.** The first version's “different N on different exit
  paths” examples were wrong: `0x492525` (CRT) has one `ret 0xc`, `0x43b30b` one `ret 0xc`, `0x459454`
  one `ret 0x10`. Dynamic: `0x492525` popped 12.
* **Callee-saved is not the rule.** Functions that write a register with no save in the prologue and no
  push anywhere: EBX 155, ECX 76, EDX 381, ESI 15, EDI 13, EBP 8 (upper bounds). Most are argument
  registers the callee consumes: of those 155 EBX writers, 129 read EBX as an input on entry. Example:
  `0x401729` (inputs EAX, EBX, EDX) saves ECX/ESI/EDI/EBP and changes EBX and EDX. Several of the rest
  are shared epilogue fragments that Ghidra made into functions (`0x41db1e`, `0x42399a`: `pop …; ret`
  reached by `jmp`).
* **Outputs other than EAX:** at 5,173 call sites, looking at up to 8 instructions after the call (one
  direct `jmp` followed), no caller reads EBX, ECX, EDX, EDI or EBP that the callee wrote without
  saving. **No EDX:EAX return was found** (the first version's “EDX output in 5/30” came from
  `CONCAT44` in decompiled `mul`/`div` code, not from callers). **ESI is an output** of two helpers,
  `0x47cd08` and `0x47ce1c`: both do `ESI += [ESI + 4·index]` and their callers read ESI; confirmed
  dynamically for `0x47cd08`.
* **Callers rely on preserved registers:** after calls to `0x4704dc`, callers read EBX, ECX, EDX,
  ESI, EDI without reloading them.
* **Flags:** at no call site does the straight-line code after the call test a flag before an
  instruction sets it (3,898 set flags first; in 1,275 the window ends first, at a call, `ret` or
  branch target). This agrees with the reviewer's independent scan of 8,887 sites. No callee returns
  in CF/ZF.

Sample (default of the script: the five functions cited in review plus 25 chosen with
`random.Random(2026)`). “in” = registers read before written on the entry path; “clob” = written,
not saved; “dyn” = registers changed in the dynamic run (`-` = none, `×` = faulted on both inputs).

| addr | in | saved in prologue | clob | ret | dyn |
| --- | --- | --- | --- | --- | --- |
| 0x401729 | eax ebx edx | ecx esi edi ebp | ebx edx | 0 | × |
| 0x4022c8 | eax ebx edx | ecx esi edi | ebx (edx pushed later) | 0 | × |
| 0x40f8aa | eax edx | ebx ecx esi edi | (edx pushed later) | 0 | - |
| 0x4237ff | eax | edx | - | 0 | eax |
| 0x428ef1 | eax | esi | edx | 0 | edx |
| 0x42eba4 | eax edx | ebx ecx esi edi | edx | 0 | × |
| 0x43b30b | eax ebx ecx edx | esi edi ebp | ebx ecx edx | 12 | × |
| 0x43ed0e | - | ebx ecx edx esi edi ebp | - | 0 | eax |
| 0x440d5e | eax ebx edx | ecx esi edi | ebx edx | 0 | × |
| 0x457e6c | eax ebx edx | esi edi | ebx ecx edx | none reached | × |
| 0x459454 | eax ebx ecx edx | esi edi ebp | (ebx ecx edx pushed later) | 16 | × |
| 0x45a60c | eax edx | ebx ecx esi edi | edx | 0 | eax |
| 0x45ea7c | eax | ebx ecx edx esi edi ebp | - | 0 | eax |
| 0x46006c | eax edx | ebx ecx esi edi | edx | 0 | eax |
| 0x46799c | eax ebx edx | - | ebx edx | 0 | eax ebx edx |
| 0x46b01e | - | ebx ecx edx | - | 0 | × |
| 0x46bc36 | eax | ebx ecx edx esi edi ebp | - | none reached | × |
| 0x46eaf8 | eax | ebx ecx edx esi edi ebp | - | none reached | - |
| 0x4704dc | - | ebx ecx edx | - | 0 | eax |
| 0x47149d | eax | ebx ecx edx esi | - | 0 | eax |
| 0x4738e0 | eax | ebx ecx edx esi | - | 0 | eax |
| 0x475431 | eax edx | ebx | edx | 0 | × |
| 0x4781e8 | eax | ebx edx | - | 0 | × |
| 0x47c7ca | - | ebx edx | - | 0 | eax |
| 0x47d220 | - | ebx ecx edx esi edi | - | 0 | eax |
| 0x489f39 | - | ebx edx | - | 0 | eax |
| 0x489f76 | - | edx | - | 0 | eax |
| 0x48adb3 | eax | ebx ecx edx edi | - | 0 | - |
| 0x48ba96 | eax ebx ecx edx | esi edi ebp | ebx ecx edx | none reached | × |
| 0x492525 (CRT) | - | ebx edx | - | 12 | eax |

Dynamic results agree with the static sets wherever a function returned: only `0x46799c` and
`0x428ef1` changed a register other than EAX, and only ones the static scan lists as clobbered.

**Evidence strength.** `ret N` and the prologue saves are exact for the decoded code. “Clobbers” are
upper bounds (local push/pop pairs are listed separately, jump-table code is missed). The output scan
is a short straight-line window, so a register read further away, or after a branch, is not seen. The
dynamic run covers 17 functions on synthetic inputs, one path each.

**For P2-02 / P2-03, do not assume:**

* that a callee preserves EBX/ECX/EDX (or, rarely, ESI/EDI/EBP): record per function its inputs, the
  registers it saves, and the registers it leaves changed, and make the native wrapper leave the
  **same values** in clobbered registers unless P2-02 shows them dead in every caller (the difftest
  compares every register);
* that EAX is the only output (`0x47cd08`, `0x47ce1c` return in ESI);
* that EDX:EAX returns exist (none found; keep the shape in tests, but don't create it from `CONCAT44`);
* that argument registers survive the call.

`ret N` can be recorded per function. The flags result needs no special handling.

## 4. Minimal replacement shipped here

*Since P2-03 the RNG is the `#[port]` `rl_game::rng::rand_with_flags`, installed by the registry
(`rl-hybrid/src/native.rs`, `RL_NATIVE`); the `native-rng` feature is gone, and the tests'
`install_rng` installs that port alone. Its guard (`check`) replaces the byte comparison below.*

The `native-rng` feature of `rl-hybrid` (off by default) replaced `0x4704dc` with `rl_game::rng`.
`Machine::new` called `spike::install_rng`, which first checked the original's first eight bytes (like
`apply_patches`) and did nothing, with a warning, if they differed. The hook computes the seed and
EAX, writes the seed at `0x497164`, EAX and the status flags, pops the return address and sets EIP;
EBX, ECX and EDX are untouched (the original saves and restores them). It sets
`State::native_hooks` (through `add_native_hook`), so the machine then refuses time slices. With the
feature off nothing changes.

Verification:

* `rng_hook_matches_the_guest_function` (real exe; skipped without `RL_INSTALL`): the real guest
  function and the hook, from identical states, give identical EAX–EBP, ESP, EIP, status flags and seed
  for 12 boundary seeds (`0`, `1`, `2`, `0x41a7`, `0x1f31c`–`0x1f31e`, `0x7ffffffe`, `0x7fffffff`,
  `0x80000000`, `0xdeadbeef`, `0xffffffff`) with all status flags clear and all set, and for 10,000
  consecutive values from seed 1. The first version claimed this without a guest-vs-native test.
* `rng_hook_runs_once_per_call`: 200,000 calls under `step(0)` leave exactly the 200,000th seed;
  `step(50)` is refused.
* `installed_rng_hook_advances_the_seed_and_flags`, `install_rng_leaves_unknown_code_alone`.

**Lockstep note (P2-05):** the original's pushes leave the caller's EBX, ECX and EDX in the 12 bytes
below the return-address slot (`[ESP-16]..[ESP-4]` after the return); the native version does not
write them. A lockstep
hash that includes the stack below ESP will differ, so hash the stack from ESP upwards, or have
wrappers reproduce the residue where it matters.

## 5. Capture (P2-05)

`rl-hybrid/src/capture.rs` records calls for the difftest (`rl_game::difftest`, `rl-tool capture`).
Unicorn 2.1.5 behaviour it depends on, each covered by `capture::tests` on a synthetic exe:

* **Memory hooks added at run time miss code translated before them**: an access that hits the TLB in
  such a block never reaches the hook (seen: the second call of a function lost its reads). Adding the
  hooks therefore flushes the translation cache and the TLB and stops the CPU at the entry
  instruction; `Machine::step` resumes there within the same step (P2-06b: a new step would shift the
  (frame, step) keys of replayed input). That cannot be done inside a nested `emu_start`, so a
  call entered there is not recorded while the hooks are off.
* **`ret` reports no `MEM_READ`** for the return address it pops; capture adds those 4 bytes itself.
* **A hook cannot be removed from inside a hook**: the binding drops the running closure. Memory
  hooks and return-address hooks are removed between time slices (`capture::idle`).
* Import stubs write guest memory with `mem_write`, which no hook sees: such bytes show up as reads
  if the guest reads them afterwards, never as writes. Since fixture version 3 (P3-CRT-stdio) each
  host call also records the bytes the stub wrote through `machine::wr32`/`wr_bytes`, and the
  difftest answers the import from them (`ReadFile` into a buffer the call had touched before).

**x87 state (P3-CRT-x87).** Each recorded call also keeps the FPU at entry and at return
(fixture version 2): control word, status word, the empty mask and the registers, read as ST0-ST7
(Unicorn has no 80-bit access to FP0-FP7 in the Rust binding) and stored by physical number. Unicorn's
`reg_reset` leaves a control word of 0 while softfloat keeps 64-bit rounding; `native::write_fpu`
therefore writes the control word only when it changed. QEMU 5 keeps no exception flags in the
status word and detects no stack faults, so neither does `rl_mem::x87`.

**Long calls (P2-06):** a recording still active when a game-loop pass ends (an empty message poll) is
dropped, and that function is never recorded again (`[capture] ... spans a game-loop pass`). Such a call
contains the main loop; while it was active every memory access of the game went through the hooks (the
main cause found for the P2-05 stall when capturing every function).

**Cost (P2-06b, measured on `menus`, all 1,108 functions):** a plain capture run with no target called
takes 12 s. Three costs come on top:
* *Entry hooks.* Unicorn walks its whole code-hook list on every hooked instruction
  (`helper_uc_tracecode`), so a target hit costs time in proportion to the number of hooks: 7.9 M hits
  x 1,108 hooks = 66 s with no recording at all. `rl-tool capture --shards K` splits the targets over
  K runs, which divides this by K per run.
* *Memory hooks.* While installed every guest load and store goes through Unicorn's slow path and a
  callback: 686 M callbacks, ~2 min, most of it Unicorn's. They used to stay on from the first
  recording of a step to its end; now the CPU is also stopped when the last active recording returns
  and the hooks come off (each re-add flushes the translations; a TLB flush alone misses accesses,
  checked). That halves an 11-function capture; with every function some recording is nearly always
  active, and long single calls (mission load, menu loops) keep them on regardless.
* *Logging.* Was a SipHash insert per byte per active recording (4.3 G); now only the first read and the
  first write of a byte in a recording are logged (per-byte sequence numbers, `capture::Epochs`). Same
  output; with the hook removal, 346 s to 200 s for one run.

**Capture stops never end a step.** `Machine::step` and the debug console's `call_guest` restart the CPU
after a capture stop (`capture::take_restart`). Before P2-06b a stop inside `call_guest` (a `dbg:` line
such as `aiexec`) cut the guest call short and the session diverged (seen on `m04-diplomacy`). `rl-tool
capture` now compares each run with the scenario's state hashes and warns on a divergence (`--no-check`
skips that, and the hashing cost of ~20-40%).

**Entries that are not calls (P2-06c).** An entry hook fires on every execution of the entry
instruction, also when another function falls through or jumps into it (29 `game` entries follow an
instruction that is not a `ret`/`jmp`, e.g. `0x467ecb` runs into the bare `ret` at `0x467ef3`; shared
epilogues such as `0x445f27`, `0x47c4b1` are reached by `jmp` with a saved register at `[esp]`). Two
consequences, both fixed: (1) recordings sharing a return all end at that `ret`, not only the innermost
(before, `0x467ecb` stayed active whenever `0x467ef3` was in the same run); (2) a re-hit entry is
skipped only right after capture's own stop there (`resumed`), not when an active recording of the
same function has the same ESP: a recording that never sees its return hid every later call from that
ESP. Together these made call counts depend on which targets share a run (4 of 1,108 on `menus`
differed between one run and 4 shards, `0x467ecb`: 111 vs 311). Now one run and 4 shards give the same
counts, equal to the entry-block executions of `RL_COVERAGE` where the entry starts a block.

## 6. Lockstep replay (P2-06)

`rl-hybrid/src/lockstep.rs`, `rl-tool record|replay|coverage`, `scenarios/README.md`.

* **Frames and steps.** A frame ends at an empty message poll (`PeekMessageA`/`GetMessageA`) and, since P4-08,
  at the guest's exit (a recording that quits thus hashes what the shutdown left; older ones stop before it). The poll is the point
  where the guest yields to the host. Frontends only inject input between `Machine::step` calls, so an
  event is keyed by (frame, step within the frame). The 256-step cap per host tick and the window/headless
  difference do not matter.
* **Virtual clock.** In lockstep mode `GetTickCount`/`timeGetTime` return frames × 1000/`RL_FPS` ms
  (divided by the game speed), not the wall clock. More than 64 calls in one frame advance it 1 ms each,
  so a busy-wait on the clock still ends. The game calls it twice per frame (`0x467bf0`, `0x43f710`).
* **What is recorded.** Messages appended to the queue, key and cursor state, game speed, the edge-scroll
  switch and debug console commands (diffed against the state after the previous step, so every
  frontend is covered), plus the RNG seed at start and size + FNV hash of each file opened for reading.
  Not recorded: the network (a lockstep run has none, `rl_host::dplay::Offline`; the `dp` debug command
  supplies received messages), and the sound mixer's progress in a window (the
  headless mixer advances per host tick, so headless replays are exact; a windowed recording may differ
  where the guest polls `GetStatus`/`GetCurrentPosition`, not seen so far). Movies use the wall clock:
  scenarios run with `--skip-intro`.
* **Audio hash** (local check, P4-03). `RL_AUDIO_HASH=file` writes a hash of each tick's mixer output in a
  headless run; `rl-tool audio-hash` compares ports off and on. It is not in `.hashes`.
* **State hash.** `lockstep::hash_range` over the writable image sections and the live heap blocks
  except DirectDraw surfaces and DirectSound buffers; the stack is left out (§4 lockstep note).
  Per range: its address and length, then its bytes as little-endian words over four independent
  multiply-rotate lanes, folded together; the image and the heap are host-allocated
  (`core::HostRam`; since P5-04 all guest memory is, and the host reads it without Unicorn), so the hash reads them in place. `RL_HASH=image` drops the heap. Hashing
  adds about 10% to a headless run (it was ~25% with FNV-1a and a copy of every range).
* **Screen hash** (P2-06d). The state hash never sees the surfaces, so each frame also gets a screen
  hash: `hash_range` over the primary surface's 8-bit pixels (keyed by its size) and the red, green
  and blue bytes of its palette's 256 entries, read in place; a fixed value before the primary
  exists. The entries' flags byte is left out: `set_palette` (`0x43ee31`) leaves it as stack residue,
  which differs with ports on, and it is not drawn. `.hashes` lines are
  `<state> <screen>`; `RL_EXPECT_HASHES` stops on either and says which; `RL_SCREEN_DUMP=frame:file`
  writes the screen as a PPM (`replay --compare` uses it).

## 7. Resumable ports (P4-05)

A port that polls for messages or keys must stop in mid-function, let the host work, and go on. Such a
port is marked `resumable` and runs on a stackful coroutine (`corosensei`; `rl-hybrid/src/resume.rs`).
Plain ports are untouched: they run on the caller's stack and pay nothing but the test of one flag.

**Writing one** (example: `rl_game::movie::play`, `0x47c82c`):

* `#[port(0x.., frame = .., abi = "..", resumable)]` and `ctx: &mut Resumable` instead of `&mut Ctx`.
  `Resumable` derefs to `Ctx`, so plain ports and helpers are called as ever; `with_stack` keeps it.
* The polls are its methods, and only its: `peek_message`, `get_message`, `get_async_key_state`,
  `dispatch_message`. They push the import's arguments as residue and put the CPU's ESP below them, so
  that console commands run between steps do not write over the port's frame. `TranslateMessage` and
  `WaitMessage` do not yield (nor does their stub).
* A callee that may yield: another resumable port is called directly (`other(ctx, ..)`, with the
  `Resumable`) or by address; guest code with `ctx.call(addr, ..)`. `Resumable::call` shadows
  `Ctx::call`; through a plain `&mut Ctx` the callee may not yield.
* Helpers that yield take `&mut Resumable` too.
* A loop around a poll keeps the original's shape. Do not add or drop a poll: each is a step.

**Where a step ends** (`Machine::step` returns), the same as on the stub path, so that recordings stay
valid:

| call | step boundaries |
|---|---|
| `peek_message`, `get_message` | one, after it; an empty queue also ends the frame (hash, pacing) before it |
| `get_async_key_state` | one if the key is down, none if it is up |
| `dispatch_message` | two, before and after the window procedure (none if the window has none) |
| `exit_process` | the last one: the frame ends (hash) and the coroutine is never resumed |

**What happens.** `step` finds the port's entry hook, makes a `resume::Task` and resumes it. A poll does
the host's work, leaves `Action::Continue` pending and suspends; `step` ends as for a stub, and the next
one resumes the task instead of starting the CPU. A nested guest call that stops on a yielding stub
suspends too, with the stub's own action pending: `step` acts on it as for the guest, and the task starts
the CPU again at the pc that leaves, until the call returns. A resumable port met in such a nested call
runs on the same coroutine. At exit a suspended task is dropped (unwound) before the CPU.

**Rules.**

* Nothing is suspended inside an `emu_start` or a hook: by the time a coroutine suspends every run has
  returned, so between steps Unicorn is at rest and may be started from anywhere.
* A plain port may not yield, on a coroutine or off it. Guest code it calls that does is the fatal
  `Yielded` of §2; a resumable port it calls panics at its first poll. `tools/yield_check.py` finds both
  from the call graph (it reads `resumable` off the sources).
* A failed nested call is fatal as in §2: the coroutine suspends and is never resumed. A panic goes out of
  `step`, as from a plain port.
* A coroutine must not keep a `&mut Uc` (or anything borrowed from it) over a suspension; `resume.rs`
  gets the machine's address again at each resume. Ports only see `Ctx`, so this does not concern them.
* The debug console cannot wait: a console call of a function that yields is cut short, as before.
* Difftest: `get_async_key_state` answers from the recorded calls; a call in which a frame ends (any empty
  message poll) has no fixture, so only replays check it. Capture records nothing inside a resumable port's
  guest calls (use `--native none`, as it does).
* `MAX_NESTED` holds on a coroutine too. Its stack is 8 MiB (`resume::STACK_SIZE`) and is used again.

## 8. The flat machine (P5-05)

`rl-hybrid/src/flat.rs` `FlatMachine`: the game with no CPU (`rising-lands --backend flat`, `RL_BACKEND=flat`;
`rl-tool replay|validate|audio-hash --backend flat`). Guest memory is the core's, laid out by `Core::map_guest`
exactly as the emulator's (image, F03 zero tail, stack, heap, import stubs with their `.idata` slots); there is no
GDT or TEB. The entry point (`crt::startup::entry`) runs on one coroutine from the first step; the polls of §7 end
steps as they do on the emulator, an exit ends the last one. Ports call ports (`Backend::native`); a call of
anything else (`call_guest`) is fatal: there is no guest code. Registers exist only as far as anyone sees them:
the entry gets Unicorn's reset values (`flat::RESET_REGS`, `flat::reset_fpu`), a stop keeps the poll's ESP, and
the debug console's `call` (trait `core::Console`) runs a port below that ESP as the emulator does, a resumable
one on a coroutine of its own that is dropped if it yields, and puts registers and x87 state back. `RL_COVERAGE`,
`RL_STUBS`, `RL_CAPTURE`, `RL_TRACE`, `RL_WATCH` and `RL_ESP_TRACE` need the emulator, and an `RL_NATIVE` selection
other than `all` stops at the first call of a port it leaves out (`rl-tool` runs those on the emulator). `RL_FLAT_ZERO_CODE=1` zeroes the exe's code sections once the ports' guards are checked (P5-05's D2 test).
