# Agent instructions

You are porting Rising Lands (Microïds 1998, `RISING.EXE`) to Rust. Its functions were ported one at a
time inside an emulator; since P5-09 the game runs as Rust only, on the exe's memory layout. Start with `docs/PLAN.md` (2 minutes), then
`docs/HANDOFF.md` (where the work stands and what comes next); after that, read only what your batch needs.

## Picking up work
0. Work on a new branch from `origin/master`. Batches run one at a time, so use the main checkout unless
   it has uncommitted changes (`git status` first; the owner's work is not yours to touch). Use a separate
   `git worktree` only for parallel agents, and remove it once the main thread has reviewed the batch
   (`git worktree remove <path>`, never `--force`). Do not run bare `git stash`; the stash stack is shared.
1. `batches/README.md`: take the lowest open batch whose dependencies are done. Claim it (see the protocol
   there) before doing anything else.
2. For a P3 batch, `docs/PORTING_GUIDE.md` is the whole procedure.
3. Finish with the batch's **Result** section filled in. The next agent depends on it.

## Saving tokens (this matters: many agents, many batches)
* Do not read `local/decomp.c` or whole RE docs. Use `rl-tool slice <addr>` for your functions, and grep
  `docs/re/` for an address when you need context.
* Look names up with `rl-tool slice <name|addr>` (prints the inventory row first), before working anything
  out yourself; whatever is already there, trust it. Do not open `inventory/*.csv` whole (440 KB); if you
  must search them, grep for one name and cap the output.
* Don't re-derive what a `docs/re/` note states as verified. Unverified notes say so.
* Keep Result sections and doc additions short and factual.

## Hard rules
* **Never commit game data or derived code**: no exe, disc files, converted assets, Ghidra output,
  disassembly listings, memory dumps or fixtures (`docs/ASSETS_AND_LEGAL.md`). `local/` is gitignored for
  this. No decompiled C in comments.
* **Exact behaviour.** The `original` rules profile must stay bit-identical to the exe (difftest of the
  stored fixtures + lockstep replay against its recordings; `docs/ORACLE.md`). Fixes go behind `Fix::*` ids listed in `docs/FIXES.md`.
* No host time, randomness or file access inside `rl-game`: use `ctx.host()`.
* `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test --workspace` before every PR
  (`tools/ci-local.sh` does them all).
* Slow checks go through the job queue, which shares this machine, the LAN hosts and the cloud between agents:
  `tools/rlq.sh run ci` and `tools/rlq.sh run validate all` (`docs/JOB_QUEUE.md`).
* Every commit message names the batch (`P3-007: economy stockpile (14 functions)`).
* Ask the project owner before changing game rules, translations (`docs/FIXES.md` C12) or anything a
  player would notice.

## Layout
`crates/` (see `docs/ARCHITECTURE.md`), `inventory/` (function and global tables, the porting status),
`batches/` (work units), `docs/re/` (reverse-engineering notes, from `rising-lands-re`), `scenarios/`
(replay scripts and hashes), `tools/` (inventory, planner, Ghidra scripts), `local/` (your private
derived data, never committed).

## Environment
`RL_INSTALL` = the `INSTALHD` folder, `RL_DISC` = the extracted disc root, `RL_USERDIR` = saves and
options. The reference disc is the PT-BR release (`docs/HOWTO.md`). Every address in this repo is for that
build of `RISING.EXE`.
