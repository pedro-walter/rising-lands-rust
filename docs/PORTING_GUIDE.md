# Porting guide (one P3 batch)

Read this, `AGENTS.md` and your batch file. You do **not** need the full decompilation, the other RE
docs or the other batches unless your batch notes say so.

## 0. Setup (once per machine)

You need the player's `RISING.EXE` and extracted disc. Run `tools/setup-re.sh` (see `HOWTO.md`,
section 10), which writes everything derived from the exe to `local/` (gitignored): the Ghidra project and
`local/decomp.c`. Later batches add `local/decomp.json` (P2-02) and `local/fixtures/`. Paths come from
`RL_INSTALL` (the `INSTALHD` folder) and `RL_DISC` (the extracted disc root).

## 1. Claim

* Parallel agents: branch `batch/P3-NNN` (or a worktree).
* In the batch file: `status: claimed`, `claimed by: <agent/session>`. In `inventory/functions.csv`, set
  the batch's rows to `wip`. Commit that alone first and push it (`master` if you are the
  only agent, else your branch; see `batches/README.md`), so other agents see the claim.

## 2. Read only your functions

```
cargo run -q -p rl-tool -- slice 0x46769d 0x4678f2 ...     # Ghidra C + disassembly, symbols applied
cargo run -q -p rl-tool -- slice --callers 0x46769d        # who calls it (to guess its purpose)
```

The slice already replaces known addresses with names from `functions.csv` (`name`) and
`inventory/globals.csv`. Prefer reading the **disassembly** when the Ghidra C is noisy (Watcom register
calls produce `extraout_ECX` and similar artefacts). The `abi` column says which registers are inputs
and outputs.

## 3. Write the Rust

* Put it in `crates/rl-game/src/<subsystem>/`. Pick the subsystem from the notes and callers, use
  `misc/` if unsure, and record it in the CSV `rust` column (`economy::stock::take`).
* One Rust fn per guest function, with the attribute and a doc comment:

```rust
/// Removes `amount` of `kind` from `clan`'s stockpile, floored at 0; also lowers the
/// theft floor `w` (see docs/re/THIEF.md). Guest `0x46792c`.
#[port(0x46792c, abi = "eax=clan:u8, edx=kind:u8, ebx=amount:u16 -> eax")]
pub fn take(ctx: &mut Ctx, clan: u8, kind: u8, amount: u16) -> u32 { ... }
```

* **Behaviour must be exact**, including original bugs. Keep the widths (`u8`/`u16` wrap, sign
  extension, `idiv` rounding toward zero, `sar` vs `shr`) and the order of side effects: writes to
  memory, calls, RNG draws. If you want to fix something, don't change the default path: add
  `if ctx.rules().has(Fix::C03) { ... }` and list it in `docs/FIXES.md`.
* Use typed views from `rl-game/src/layout/` for records and globals. Add any new field or global you
  identify to the layout **and** to `inventory/globals.csv`.
* Calls to other game functions go through their Rust names, which are always native in bottom-up mode.
  Calls to CRT routines go to `rl_game::crt`. Calls to imports (file, sound, screen) go to `ctx.host()`
  services.
* Never read host time, host RNG or the host filesystem directly. Use `ctx.host()`.
* Jump tables / switch statements: one `match` per table. Keep case values in hex, as in the disassembly.
* No assembly or decompiler output in comments. Write what the code does in your own words, and add
  addresses where they help.
* x87 code: use `f64` and keep the operation order. If the difftest shows bit differences, use
  `rl_mem::x87` helpers (80-bit). Note it in the batch result.

## 4. Name things

Give each function a `name` in the CSV (snake_case, subsystem-qualified: `economy_stock_take`) and a
one-line `notes`. Name every global you understood in `globals.csv`. These names flow back into the
Ghidra project (`tools/ghidra/ImportNames.java`), so every later slice gets easier to read.

## 5. Test

1. `cargo test -p rl-game`. Add a unit test on a synthetic `Flat` memory wherever the logic is non-trivial
   and the test needs no game data.
2. **Difftest** every function (needs the local exe and fixtures):
   ```
   cargo build --release -p rising-lands -p rl-tool
   target/release/rl-tool capture --scenario all 0x46769d 0x4678f2   # once, if no fixtures exist
   target/release/rl-tool difftest 0x46769d 0x4678f2 ...
   ```
   Capture runs the game headless with every port off (`RL_NATIVE=none`), caches each scenario's run in
   `local/capture/` and writes up to 64 calls per function to `local/fixtures/<addr>/<n>.bin`. Name
   only your batch's functions: a run then costs about as much as a plain replay (all eight scenarios,
   four at a time, `-j 4` by default, take a few minutes). Capturing every function needs `--shards`
   (default `-j` above 64 targets). The
   difftest compares every register, EIP and the memory written; stack bytes below the returned ESP are
   residue and are not compared. A register the original clobbers that no caller reads may be excused
   with `--clobber-ok edx` (say so in the Result). It must pass for every captured call. If a function is never called in the standard scenarios, either
   add a scenario (`scenarios/*.script`) that reaches it, or mark the row `ported` with note
   `unverified: <why>`. Reviewers treat those as debt.
3. **Lockstep smoke**: `target/release/rl-tool replay m01-5min` (every port on) must match the recorded
   state hashes (`scenarios/m01-5min.hashes`). Run the scenario that exercises your subsystem too (see
   `scenarios/README.md`); on a divergence `rl-tool replay --bisect NAME` names the port and the bytes.

## 6. Finish

* CSV rows → `ported`. They become `verified` when a lockstep scenario that runs them passes (by hand for
  now: `rl-tool coverage` shows which scenarios run a function, there is no `--mark-verified` yet).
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
