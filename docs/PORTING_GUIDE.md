# Porting guide (one P3 batch)

Read this, `AGENTS.md` and your batch file. You do **not** need the full decompilation, the other RE
docs or the other batches unless your batch notes say so. The reference batch done by hand with this
guide is P2-07 (`crates/rl-game/src/economy/`, `diplomacy.rs`, `players.rs`): copy its patterns.

## 0. Setup (once per machine)

You need the player's `RISING.EXE` and extracted disc. Run `tools/setup-re.sh` (see `HOWTO.md`,
section 10), which writes everything derived from the exe to `local/` (gitignored): the Ghidra project,
`local/decomp.c`, `local/disasm.txt` and `local/decomp.json`; capture adds `local/fixtures/`. Paths come
from `RL_INSTALL` (the `INSTALHD` folder) and `RL_DISC` (the extracted disc root). In a worktree under a
hidden directory (`.claude/worktrees/...`) Ghidra refuses `local/`: set `RL_LOCAL` to a folder outside it
(or to the main checkout's `local/`); `rl-tool slice` reads `RL_LOCAL` too. Keep `RL_INSTALL` set: the
slice then prints each function's `check` value.

## 1. Claim

* Parallel agents: branch `batch/P3-NNN` (or a worktree).
* In the batch file: `status: claimed`, `claimed by: <agent/session>`. In `inventory/functions.csv`, set
  the batch's rows to `wip`. Commit that alone first and push it (`master` if you are the
  only agent, else your branch; see `batches/README.md`), so other agents see the claim.

## 2. Read only your functions

```
cargo run -q -p rl-tool -- slice 0x46769d 0x4678f2 ...     # inventory row, Ghidra C, disassembly
cargo run -q -p rl-tool -- slice --callers 0x46769d        # the call sites in its callers instead
cargo run -q -p rl-tool -- slice --asm-only 0x467666       # e.g. a fragment it jumps into
```

Per function the slice prints a header (status, batch, `abi`, `pop`, `clobbers`, `abi_notes`, size,
`check`, callees, callers, globals read and written, notes), then the C without variable declarations
(`--full` keeps them) and the disassembly of the function's `ranges`. Known addresses are replaced by
names from `functions.csv` and `globals.csv` (`stockpile+0x2` = 2 bytes into the `stockpile` global).
Prefer the **disassembly**: the Watcom register convention makes Ghidra's C unreliable (`in_EAX`,
`unaff_EBX`, `extraout_ECX`, wrong parameter lists, `CONCAT` noise), and the exact widths and flags are only
there.

## 3. Write the Rust

* Put it in `crates/rl-game/src/<subsystem>/` (or `<subsystem>.rs`). Pick the subsystem from the notes and
  callers, use `misc/` if unsure, and record it in the CSV `rust` column (`economy::stock::take`).
* One Rust fn per guest function, with the attribute and a doc comment (`economy/stock.rs`):

```rust
/// Guest `0x46792c`: takes `amount` from the stock of `kind` for `clan`, then from its theft
/// floor, each floored at 0.
#[port(0x46792c, abi = "eax=kind:u8, edx=amount:u16, ebx=clan:u16", check = 0x656a_a105, clobbers = "eax, ebx, eflags")]
pub fn take(ctx: &mut Ctx, kind: u8, amount: u16, clan: u16) { ... }
```

* **The attribute** (grammar in `crates/rl-port-macros/src/lib.rs`):
  * `abi`: the inputs and outputs of the inventory's `abi` column, typed by the width the code really
    uses (`and eax, 0xff` → `u8`, `mov ax, bx` → `u16`). Read the disassembly to get the widths right,
    not Ghidra's parameter list (for `0x46792c` it shows two parameters; the code takes kind in AL,
    amount in DX and clan in BX).
  * `check`: the value in the slice header (the hook is not installed on another exe).
  * `clobbers`: the inventory's `clobbers` column plus `eflags`. No caller reads them (`docs/HYBRID.md`
    §3), so a port need not reproduce them; the difftest skips them for that port. Don't excuse
    anything else, and don't use `--clobber-ok` for it.
  * Outputs must be exact in all 32 bits. When the original returns a byte or word in a register whose
    other bits are left over (`mov al, ...` after EAX held something else), take and return the whole
    register (`eax -> eax`, `u32`) and add a clean Rust fn next to it for Rust callers:
    `players::controller_reg` / `controller`, `diplomacy::allied_reg` / `allied`. Zero-extended results
    are returned as unsigned types (`attitude_bits -> u16`); a signed return type would sign-extend.
* **Behaviour must be exact**, including original bugs. Keep the widths (`u8`/`u16` wrap, sign
  extension, `idiv` rounding toward zero, `sar` vs `shr`, signed `jg` vs unsigned `ja`, a check that is
  `> 4` rather than `>= 4`) and the order of side effects: writes to memory (a store right after its own
  reads), calls, RNG draws. A divide error in the original becomes a panic (`economy::storage::spend`).
  If you want to fix something, don't change the default path: add `if ctx.rules().has(Fix::C03) { ... }`
  and list it in `docs/FIXES.md`.
* Use typed views from `rl-game/src/layout/` for records and globals. Add any new field or global you
  identify to the layout **and** to `inventory/globals.csv`; drop an *unverified* mark once the code
  confirms the offset and width.
* Calls to other game functions: call their Rust fns directly (`stock::take(ctx, ...)` inside
  `storage::spend`); in bottom-up order they are all ported. A tail `jmp` into a **retired fragment**
  (the planner notes "jumps into fragment X") is part of your function: port its code inline.
  Calls to CRT routines (`0x48d3c8` and up) and to functions that are not ported yet go through
  `ctx.call(addr, Regs { .. }, &[stack args])` until they are (there is no `rl_game::crt` yet, P3-CRT).
  Calls to imports (file, sound, screen) go to `ctx.host()` services.
* **Stack frames.** Every port's callees must enter at the ESP the original gives them (a callee
  that reads a stale local, or a DirectSound local, finds it there). Declare the frame the
  prologue builds, saved registers plus locals and never the return address, as
  `#[port(0x.., frame = 0x2c, ..)]`. A direct call of another port (`callee(ctx, ..)`) pushes the
  callee's stack arguments and return address itself, as `ctx.call` does; a tail `jmp` into a
  port calls `__port_entry_<name>(ctx, ..)` instead, which pushes nothing. Locals at the
  original's offsets: `ctx.with_stack(n, |ctx, base| ..)` gives the `n` bytes below the entry
  ESP (`ctx.sp()`, which a `frame` does not move); calls inside go below both. A port that pushes
  something mid-body (a saved register around one call) reserves it with a nested `with_stack`.
  `n` counts from the entry ESP even in a framed port, so locals of the frame need `n` = the
  frame. A callee whose `pop` is larger than its named stack arguments pushes nothing: its
  caller reserves the arguments and the return address (`with_stack(4 + pop, ..)`).
  To check, run the scenarios with `RL_ESP_TRACE=1` once with `--native none` and once with
  `all`: each run writes every ported call's entry ESP and its caller's to `esp_trace.txt` in its
  user directory (`local/replay/<scenario>/user-run0/`); `tools/esp_trace_diff.py NONE... --
  NATIVE...` lists the caller-to-callee distances that differ.
* Never read host time, host RNG or the host filesystem directly. Use `ctx.host()`.
* Jump tables / switch statements: one `match` per table. Keep case values in hex, as in the disassembly.
* No assembly or decompiler output in comments. Write what the code does in your own words, and add
  addresses where they help.
* x87 code: keep the operation order. Values on the FPU stack are `abi` items too: an input
  `st0=x:F80` (or `:f64`, rounded to nearest) is popped by the wrapper, an output `st0` is pushed
  (`st0=x:F80 -> st0` replaces ST(0); inputs and outputs are each `st0`, `st1`, ... from 0). For
  anything else (condition codes, a depth that depends on the path, guest calls that take FPU
  arguments) read and write the whole state with `ctx.fpu()` / `ctx.set_fpu()` (`rl_mem::x87::Fpu`).
  Do the arithmetic with `rl_mem::x87` (`F80::mul`, `sub`, `sqrt`, `compare`, `to_f64_mode`),
  rounded with `fpu.round()` from the guest's control word: the game runs at 53-bit precision, but
  a constant loaded with `fld tbyte` or a sum of three terms is not an `f64` computation. Unicorn's
  `fpatan` (and `fsin`, `fcos`, `f2xm1`...) go through the host's `f64` libm: use the same `f64`
  function on the operands rounded to double. The difftest compares the control word, the status
  word (TOP and C0-C3), the tags and every valid register; refresh old fixtures with a capture
  (version 1 fixtures have no FPU state). Example: `crt/x87.rs`.

## 4. Name things

Give each function a `name` in the CSV (snake_case, subsystem-qualified: `economy_stock_take`) and a
one-line `notes` in your own words (replace the v0 snippet). Name every global you understood in
`globals.csv`. `tools/setup-re.sh` pushes these names into the Ghidra export
(`tools/ghidra/ImportNames.java`); rerun it after merging so every later slice is easier to read.

## 5. Test

1. `cargo test -p rl-game`. Add a unit test wherever the logic is non-trivial and the test needs no game
   data: `rl_game::port::testing::FlatBackend::default()` gives a `Ctx` over synthetic `Flat` memory
   (`economy/storage.rs`, `diplomacy.rs`).
2. **Difftest** every function (needs the local exe and fixtures):
   ```
   cargo build --release -p rising-lands -p rl-tool --features emu   # capture and the checks against the original
   target/release/rl-tool capture --scenario all 0x46769d 0x4678f2   # once, if no fixtures exist (needs --features emu)
   target/release/rl-tool difftest 0x46769d 0x4678f2 ...
   ```
   Capture runs the game headless with every port off (`RL_NATIVE=none`), caches each scenario's run in
   `local/capture/` and writes up to 64 calls per function to `local/fixtures/<addr>/<n>.bin`. Name only
   your batch's functions: a batch-sized capture costs about as much as a plain replay (all eight
   scenarios, one per core by default). Capturing every function needs `--shards` (default `-j`
   above 64 targets). The difftest compares every register except the port's `clobbers`, EIP, the x87
   state and the memory written; stack bytes below the returned ESP are residue and are not compared. It must pass for
   every captured call. A function with no fixture is never called in the standard scenarios: either add
   a scenario (`scenarios/*.script`) that reaches it, or mark the row `ported` with note
   `unverified: <why>`. Reviewers treat those as debt.
3. **Lockstep**: `target/release/rl-tool replay all` (every port on) must match every scenario's recorded
   state hashes. On a divergence `rl-tool replay --bisect NAME` names the port and the bytes.
   While iterating, use the quick check: `target/release/rl-tool validate --ports 0x46769d,0x4678f2`
   runs the difftest of those ports, then `replay --native all` of only the scenarios whose coverage
   runs one of them (`local/replay/<scenario>/coverage.csv`; run `rl-tool coverage all` once, and
   again after scenarios change), and stops at the first failure. Every replay stops at its first
   divergent frame, so a broken port shows up in seconds.
   The final check is still mandatory before the batch is done, and is one command:
   `target/release/rl-tool validate all` runs the difftest of every port and `replay all` twice (the flat machine);
   `validate --backend emu all` (build with `--features emu`) runs `replay all` on the emulator and
   `replay --native none --twice all` instead, on one pool of threads (about 6 min on 16 threads) and prints
   a pass/FAIL line per check. Build the whole workspace first
   (`cargo build --release`, plus `--features emu` for the checks against the original): the replays run `target/release/rising-lands`, not only `rl-tool`.
   Stack frames: `rl-tool validate --esp-trace --no-difftest SCENARIO...` with the scenarios that
   reach your ports (the trace adds about 20% to a `--native none` run; every scenario works too),
   then `tools/esp_trace_diff.py` on `user-none-run0/esp_trace.txt` and
   `user-all/esp_trace.txt`. It must list nothing for a caller or callee in your batch; with
   `--new-pairs` it also lists calls the original never makes (a helper called directly where the
   original goes through a wrapper, a direct call for a tail `jmp`): none may involve your ports.
4. **Yield check**: `python3 -I tools/yield_check.py inventory/functions.csv --check` must exit 0 (CI runs
   it). A ported function not marked `resumable` (`docs/HYBRID.md` §7) must not reach a yielding import (message pumps, GetAsyncKeyState, DirectPlay)
   through guest code. Functions deferred to P4 (`docs/YIELD_PLAN.md`, group D) are not batch work.

## 6. Finish

* CSV rows → `ported` when the difftest passes. They become `verified` when a lockstep scenario that runs
  them passes (by hand for now: `target/release/rl-tool coverage all` writes
  `local/replay/coverage-functions.csv` with the scenarios that run each function; there is no
  `--mark-verified` yet). A function no scenario runs stays `ported`.
* Fill in the batch file's **Result** section in a few lines: names, globals, surprises, anything the next
  wave should know, unverified functions.
* If you learned something about game rules, add it to the right `docs/re/*.md`. Keep it short and
  factual, and mark what was verified in play.
* `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test --workspace`. Then publish as
  `batches/README.md` says (direct push to `master`, or a PR), titled
  `P3-NNN: <subsystem> (<n> functions)`.
* Cut the next batches only if asked: `python3 -I tools/plan_batches.py next -n 3 --write`.

## When something blocks you

* A function is really data or a jump-table fragment that Ghidra mis-split: mark it `retired` with a note,
  fix its caller's batch, and report it in the result.
* A callee is wrong in the inventory (an indirect call that was missed): add it to the CSV `callees`. If it
  is not ported yet, stop that function, set it back to `todo`, and say so in the result.
* The difftest fails and you cannot find why within a reasonable effort: leave that function `todo`,
  remove its `#[port]` registration, and write what you found.
