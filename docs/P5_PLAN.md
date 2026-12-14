# P5 plan: de-emulation (written 2026-12-11, from the code after P4-10)

> Done (P5-01 to P5-09). Unicorn is removed; the last state with it is the tag `emu-final`. What checks
> the port now: `ORACLE.md`.

Goal (`docs/PLAN.md`): `cargo run` plays all scenarios on flat memory, no Unicorn. Batches `batches/P5-01.md` .. `P5-09.md`, one agent
each, in order, one at a time. The game stays playable and every replay bit-identical after each: the Unicorn build stays the
default and the reference until P5-08, and the flat machine is checked against the same recordings.

## Starting point

* No import stub is reached and no guest instruction runs in 47 of 48 scenarios; `m01-marks` runs three retired functions by hand.
* `rl-game` never depends on Unicorn: ports run on `Backend` (`port.rs`). A flat test backend already exists there (`FlatBackend`
  in the tests, `rl_mem::Flat`). The whole program is one `corosensei` coroutine from `crt::startup::entry`.
* The memory the state hash reads is already host memory (`HostRam`), not Unicorn's.
* CI has no game data, so it cannot replay anything: replays and the difftest of fixtures are local checks only.

## What still depends on Unicorn

| what | where | in P5 |
|---|---|---|
| the CPU, memory map, `HostRam` mapping, GDT/TEB, code hooks | `rl-hybrid/src/machine.rs` (1.3 kloc) | replaced by `FlatMachine` (P5-05); memory is `Flat`/`HostRam`, no GDT, TEB or hooks |
| port hooks at guest entries, nested guest calls, `Action`/`Frame`/trampoline | `native.rs`, `machine.rs` | gone: `Backend::native` and direct calls; `call_guest` is an error (P5-03 proves it unreachable) |
| coroutine stack handling (`resume.rs`, `Machine::spare_stack`, the nested `emu_start` rules) | `resume.rs`, `machine.rs` | `corosensei` stays (the pump yields inside ports); the nested-run rules and spare stack go (P5-05) |
| guest-ABI shims: import stubs (`ret N` at `STUB_BASE`), `win32::call_import` (1.2 kloc), `com.rs`, `dplay.rs` guest side | `rl-hybrid` | emu-only; census says zero reach; the import slots in `.idata` keep their addresses (hashed) (P5-05, P5-08) |
| host state in Unicorn's user data (`State`); `&mut Uc` in the pump, clock, lockstep, audio hash, input, frontend | `machine.rs`, `lockstep.rs`, `win32.rs`, `input.rs`, `frontend.rs` | `Core` without `Uc` (P5-04) |
| patches and hooks on guest bytes: F03, F04, F06 (`apply_patches`), F05 (`0x47b8b1`), F16 (`0x48aad4`) | `machine.rs` | deleted (P5-03); F05 and F06 were missing from their ports and went in there |
| debug console `call` and commands that call guest functions | `debug.rs` (`call_guest`) | `Ctx::call` into ports (P5-06) |
| fixtures capture, ports-off `record`, `coverage`, `stubs` census, `RL_TRACE`/`RL_WATCH`, `--native none` | `capture.rs`, `coverage.rs`, `stubs.rs`, `rl-tool` | emu-only (P5-08), removed in P5-09 |
| synthetic difftest | `synthetic.rs`, `rl-tool/src/synthetic*` | emu-only, same |
| experiments | `spike.rs` | tests only; removed in P5-09 |
| float behaviour copied from Unicorn: `fpatan` = host `atan2`; x87 model of `rl-mem/src/x87.rs` is already own code | `crt/x87.rs` | own `atan2` (P5-07) |
| build | `unicorn-engine` 2.1 (C, cmake), `vendor/unicorn-engine-sys` (patched hook dispatch, 6.8 MB), `[patch.crates-io]` | optional feature (P5-08), deleted (P5-09); no C toolchain needed for the default build |
| exe image and data | `rl_mem::pe`, `Flat::from_exe`, `lockstep::writable_sections` (goblin) | unchanged in P5: the exe is read for its sections (D2; P5-05 tests whether `.text` is needed) |

What does **not** depend on Unicorn: the difftest of fixtures (`rl-game/src/difftest.rs`, `rl-tool difftest --dir`), the replay
driver's logic, `rl-platform`, `rl-host`, the savegame ports (game saves are guest memory dumped by ports).

## What is lost without the emulator

* New fixtures (`capture`) and synthetic calls: the original cannot run to give an answer.
* Replays with ports off (the proof that the recordings still come from the original exe) and `--native none --twice`.
* Guest-instruction coverage and the stub census (their answer is zero by then).
* `RL_TRACE`/`RL_WATCH`/ESP trace, `--bisect` by port switching (a flat divergence is found by `--compare` and the frame hash).
* Any change to a port is then checked by replays ports-on against the committed `.hashes` (made by the original) and by the
  difftest of the fixtures already captured: both stay valid as long as memory stays at the original's layout (until P6 moves a subsystem).

**Long-term oracle** (P5-01): (1) `scenarios/*.rec` and `.hashes` in git; (2) the fixture archive (9.5 GB, 828 functions, local, outside
the repo) with its manifest; (3) the git tags `emu-pre-p5` (P5-01) and `emu-final` (P5-09), from which the emulator and its tools build
again; (4) `docs/ORACLE.md` with the thin spots. Before removal also: owner decision D3 (multiplayer), the cross-platform check (D5).

## Owner decisions (2026-12-11: D1, D3, D4, D6 decided; D2, D5, D7 recommended defaults, no objection)

* **D1 = (b)**: the emulator stays behind the `emu` feature, off by default, until P6 moves the first subsystem; then it is deleted. P5-09 waits for that.
* **D4 = (a)**: port the two functions `m01-marks` calls (P5-02 is unblocked).
* **D6**: the fixture archive goes in `local/oracle-archive/` (gitignored, inside the repo). PIN: delete it once we are sure things work; ask the owner first.
* **D3** (multiplayer first): answered 2026-12-11: yes, before P5-09, by two copies of the game on this machine (MP-01), plus desync
  detection and resync (MP-02) and optional computer clans run by the host (MP-03). `docs/MULTIPLAYER_PLAN.md`.


| id | question | options | recommendation |
|---|---|---|---|
| D1 | Keep the emulator as an optional dev tool, or delete it? | (a) delete in P5-09 with the tag `emu-final`; (b) keep the `emu` feature (off by default) as long as the memory layout is the original's, delete when P6 moves the first subsystem; (c) keep for good | (b). It costs a feature flag and the vendored patch, and it is the only way to get a new fixture or a ports-off run until P6 changes the layout. P5-09 then waits for that. |
| D2 | Is `RISING.EXE` still needed at run time after P5? | (a) yes, read its sections at each start; (b) `tables.bin` made once from the exe (`docs/ASSETS_AND_LEGAL.md` already promises it); (c) the game without the exe | (a) in P5: bit-exact, nothing to convert, still the player's own file. (b) is a P6 item, when the data leave the original layout. P5-05's `.text`-zero experiment says how much of the exe is read at all. |
| D3 | Must multiplayer be tested before the emulator goes? 20 rows are only `ported` (P4-04: one process, offline network) and C15 (crash on lost session) is open | (a) no, ever; (b) not before P5-01..08 (no block), but before P5-09 deletes the only oracle; (c) before P5-05 | (b): a two-peer run (loopback `mp-2p-lan` or a real LAN) with the emulator still there, recorded. Report as untested until then. |
| D4 | `m01-marks` calls retired code from the console | (a) port the two routines (550 bytes), keep the scenario and its hashes; (b) mark it emulator-only and let it leave with the emulator; (c) rewrite and re-record (not without your say-so) | (a): 48 of 48 scenarios keep working on the flat machine, no recording changes, and the scenario stays a guard for the build-bar drawing. |
| D5 | Cross-platform replay: CI cannot (no game data) | (a) trust the unit tests; (b) once, by hand, `rl-tool replay all` on Windows and macOS after P5-07 | (b), once, then again when a release is cut. |
| D6 | Where does the 9.5 GB fixture archive live? (derived data: never in the repo) | external disk; private bucket; compress only what is needed (crt and ports with few scenario calls) and regenerate the rest from the tag | external disk with the zstd archive plus the manifest; regeneration from `emu-pre-p5` as the fallback. |
| D7 | Pacing: `docs/PLAN.md` and `docs/ARCHITECTURE.md` still say P5's loop is `rl-platform`'s fixed tick | keep the original's frame and `GetTickCount` pacing (decision Q2 of P4); change it in P6 only | keep Q2; fixing the old text is part of P5-09. |

## Batches

| id | what | depends on | model |
|---|---|---|---|
| P5-01 | keep the oracle: tag, archive, thin spots, `docs/ORACLE.md` | P4-11 | sonnet |
| P5-02 | `m01-marks` per D4 | P5-01, D4 | sonnet |
| P5-03 | prove no guest code can run; delete guest-address patches and hooks | P5-02 | opus |
| P5-04 | host state without `Uc` (`Core`) | P5-03 | opus |
| P5-05 | `FlatMachine`, `--backend flat` in the tools, `.text` experiment | P5-03, P5-04 | opus |
| P5-06 | frontend, debug console, audio on the flat machine | P5-05 | opus |
| P5-07 | own `atan2` (platform-independent `fpatan`) | P5-01 | opus |
| P5-08 | `emu` feature, flat by default, CI both ways | P5-06, P5-07 | sonnet |
| P5-09 | remove Unicorn (gated on D1, D3 = MP-01..03) | P5-08, MP-03 | sonnet |

## Docs outdated by this plan

`docs/PLAN.md` and `PLAN_DETAILS.md` said P5 is "~4 batches" and that the loop becomes `rl-platform`'s fixed tick (see D7; the decision
of P4 kept the original's pacing); `docs/ARCHITECTURE.md` "Pure mode" says the same and names `State::alloc` from `rl-emu`;
`PLAN_DETAILS.md` says the P5 exit is `--no-default-features` (it is `--features emu` that is added, so the default build is flat);
`docs/ASSETS_AND_LEGAL.md` promises `tables.bin` (D2). P6 (idiomatic refactor, opt-in fixes, mods) is unchanged in `docs/PLAN.md`, but its
oracle argument changes: once a subsystem leaves the original memory layout, its fixtures and the hashes of that subsystem no longer apply,
so P6 batches need their own checks (replays compare observable output: screen and audio hashes, not state bytes).
