# Where we left off (handoff)

Cold-start page: state, how to work, what comes next. Keep it short; details are in the batch files' Results and
the git log. Last updated 2026-12-13, after P5-08.

## PIN: oracle archive

**`local/oracle-archive/` (P5-01, fixtures archive, gitignored): keep it (owner, 2026-12-13); remind the owner again once P5 is done (P5-09), and delete only when they say so.**

## Owner decisions of 2026-12-11

D1 = keep the emulator behind the `emu` feature (off by default) until P6 moves the first subsystem, then delete (P5-09 waits for that); D4 = port the two
functions `m01-marks` calls (P5-02 unblocked); D6 = archive in `local/oracle-archive/`; D2, D5, D7 as recommended.
D3 answered the same day: multiplayer is tested before the emulator goes, by two copies of the game on this machine; plus optional computer
clans run by the host only, and desync avoidance/resync. Plan and findings: `docs/MULTIPLAYER_PLAN.md`; batches MP-01, MP-02, MP-03.

## State

* Phase P4 (host cut-over, `docs/P4_PLAN.md`) is done: P3, P4-01 to P4-11. P4's exit check (P4-11): 0 import stubs reached; guest code in 1
  of 48 scenarios only. P5-01 (keep the oracle) is done: tag `emu-pre-p5`, `docs/ORACLE.md`, `tools/oracle-archive.sh`, archive verified. Owner decisions of 2026-12-13: C18 and C19 stay on (resync, no message); the refusal toast and C20's texts are confirmed; C20 stays off by
  default and the lobby keeps needing two humans (a single-player skirmish against computer clans is a P6 feature); C16: no movie on an alliance, done in MP-05.
  MP-01 (two copies on loopback, `rl-tool mp-pair`), MP-02 (handshake, desync check, resync) and MP-03 (optional computer
  clans run by the host, C20) and MP-04 (C17, right click sends command 0x3) are done. P5-02 is done (`m01-marks` runs no guest code: the two console routines are `hud::panels` ports). P5-03 is done: `RL_NO_GUEST=1` makes any guest instruction fatal, a test checks every literal call target is a port, the guest-byte patches and hooks are gone; F05 and F06 were missing from their ports and went in (owner to confirm, `batches/P5-03.md`). P5-04 is done: `rl-hybrid/src/core.rs` `Core` (host state and all guest memory, no `Uc`); pump, clock, lockstep, hashes, input, netsync take `&mut Core` (`batches/P5-04.md`). P5-05 is done: `rl-hybrid/src/flat.rs` `FlatMachine`, `--backend flat` in `rising-lands` and `rl-tool` (48/48 replays, audio identical, 2.2x faster; D2: only the 36-byte digit table at `0x48c31c` is read from BEGTEXT; `batches/P5-05.md`). P5-06 is done (frontend, console and audio on the flat machine; flat validate, audio and ci-local green; `batches/P5-06.md`). The owner's window check of `rising-lands --backend flat` (2026-12-13) passed. Open: the window's maximized state is not kept between runs (not handled yet; owner: fix later). The rest of the checklist (menus, sound, F10/F11, save/load, quit, debug console) also passed. P5-07 is done: `fpatan` uses an own correctly rounded `atan2` (`rl_mem::x87::atan2`); glibc differs by one ulp on rare operands, accepted by the owner as C21 (`docs/FIXES.md`); validate all passed. P5-08 is done: the flat machine is the default and the emulator is behind the `emu` feature, off by default (`batches/P5-08.md`; the owner's window check of the default build is pending). **Next: P5-09 waits for P6 (D1), so no P5 batch is ready.** D3's
  MP-01 .. MP-05 are done.
  The owner did P4-08's window check on 2026-12-11: all checks pass.
* No guest code runs in any of the 48 scenarios (`coverage --native all`: 0 of 1864 game functions), start-up and exit included. No import stub is reached. The whole run is one coroutine, from the entry point (`crt::startup::entry`).
  The cold C runtime is ported too (P4-10): no `todo` row is left.
* The guest's exit ends a frame, so a scenario that quits (`menu-quit`, `m01-quit`) compares what the shutdown left.
* `inventory/functions.csv` (`python3 -I tools/plan_batches.py status`): game region 1264 verified, 31 ported, 568 retired, 1 n/a; crt region 162 verified,
  109 retired. No row is `todo`.
* 48 scenarios. `rl-tool validate all`: all replays identical, **0 difftest failures expected** (times below). `rl-tool audio-hash all` identical.

## How to work (the owner's standing rules)

* **One batch at a time, by one agent, then wait for the owner's go-ahead** before the next one. Claim, work and finish as
  `batches/README.md` says: straight to `master`, no PR, no worktree, no force push, no bare `git stash`.
* Push progress as you go and keep the batch file current, so that another agent can take over at any point.
* Done means `tools/ci-local.sh` green and `rl-tool validate all` clean. GitHub CI is not awaited; a red run is looked at
  before the next batch is marked done. Its macOS job often fails only because no runner is free: that is not a break.
* While the owner uses the computer: `nice -n 19 ionice -c 3 taskset -c 0-5,8-13` before every heavy command, 12 jobs, one heavy
  command at a time, a `timeout` on the long ones. Stop only your own processes, by id: no `pkill` or any kill by name
  (the owner may have the game open).
* Original behaviour stays bit-identical. Never re-record a `.rec`/`.hashes` to make a replay pass, and never relax a check
  (difftest, yield check, stack check, a clobber hiding a real difference): leave it failing and report it.
  No change of rules or of anything a player notices without asking.
* Names from the game's symbol file `RISING.SBL` may be used if they are sensible English (translate French ones); the file, a dump of it or
  its raw list of names are never committed. Nor is any game data, fixture, disassembly or decompiled C: the repo is public.
* Multiplayer: two copies on one machine (MP-01, `batches/MP-01.md` Result): shared state equal host/joiner and ports on/off per step
  for `idle` and `cmds`; the 20 rows are `verified`. Not tested: two machines, 3-4 players, a non-host leaving. C15 is fixed (ports on);
  C16 (ally faults the exe ports off; fixed in MP-05, ports on, network games only) and C17 (right-click deselect: fixed in MP-04, ports on, network games only; the owner approved), `docs/FIXES.md`.
  MP-02 (`batches/MP-02.md` Result): protocol 2 refuses another build, rules profile or game files; C18 (host's seeds at the
  start) and C19 (hash check every 30 steps, resync from the host's memory) in `rl-hybrid/src/netsync.rs`, both on (owner confirmed 2026-12-13, as is the refusal toast). Pairs `drift`, `build`, `map` show them working. Scenarios, unit tests and
  `validate` open no sockets; only `rl-tool mp-pair` does, on loopback, never UPnP (`RL_NO_UPNP=1`).
  MP-03 (`batches/MP-03.md` Result): C20, computer clans in a network game, off by default (host's F10 row "CLAS DO COMPUTADOR EM
  REDE", `RL_MP_AI=1`): only the host runs them and sends what their ticks wrote; peers write it. Pairs `ai`, `ai-ally`, `ai-long`.
  Texts and default confirmed; one human may not start alone (owner, 2026-12-13).
* Fix a reported mismatch right away unless it needs more ports. Unit tests for a port come after it is verified working.
* If a command is refused, do without it and say so.

## Tools

* Env: `RL_INSTALL=$HOME/development/rising-lands-re/original/INSTALHD`, `RL_DISC=$HOME/development/rising-lands-re/original`.
  `cargo build --release --workspace` before any replay: replays run `target/release/rising-lands`.
  Add `--features emu` for capture, record, coverage, stubs, ports-off runs and `--backend emu` (P5-08).
* Oracle (tag, archive, thin spots): `docs/ORACLE.md`. `local/fixtures` now has 1151 function directories.
* Fixtures: `rl-tool capture --scenario NAME --out DIR ADDR...`, `rl-tool difftest --dir DIR`, then copy them into `local/fixtures`.
  Into `local/fixtures` itself, give every address in one call: a capture of one address wipes it.
* Synthetic difftest, for a function no scenario runs: `rl-tool difftest --synthetic N [--seed S] [-j N] ADDR...|all` runs the original
  (in Unicorn, from the memory the start-up leaves) and the port on N made-up calls, and compares them as fixtures are. The same seed
  gives the same calls; `--only K` runs call K alone, `-v` shows it whole. Besides failures it prints the original's faults and hangs
  (not compared), and its instructions never run and jumps that went one way only: an input class the generator lacks.
  A row needs a generator: `crates/rl-tool/src/synthetic/generate.rs` (70 crt rows have one, seconds for `1000 all`). It needs the exe, so CI does not run it.
  Known: about 2 to 3 calls in 100,000 of `0x4925ba`/`0x4925ff` fails by 1 ulp, the emulator's (host libm) rounding; see P4-10's Result.
* The flat machine is the default (`--backend emu` or `RL_BACKEND=emu` for the emulator; runs with ports off always use it). `validate all`
  (default build: difftest, two flat runs) about 4 min; `validate --backend emu all` (`--features emu`: also ports off, against the original) about 10 min.
* `RL_NO_GUEST=1`: any guest instruction is a fatal error (ports-on runs; `rl-tool` drops it for ports-off runs). `validate all` runs clean with it.
* `rl-tool validate --ports A,B`: quick check while iterating (reads `local/replay/*/coverage.csv`, made by `rl-tool coverage`).
  `rl-tool coverage --native all` needs a `--work` of its own (say `local/replay-cov-native`), or it overwrites that index.
* Stack check: `rl-tool validate --esp-trace --no-difftest SCENARIO...`, then `tools/esp_trace_diff.py --new-pairs` (`docs/PORTING_GUIDE.md` §5).
* `rl-tool stubs all`: the import stubs still reached, and by whom. `rl-tool audio-hash all` after touching sound or shutdown.
* A function no scenario reaches: a short scenario that pokes what it needs and runs `call <addr> ..` from the debug
  console (`scenarios/m05-script-*.script`, `docs/re/DEBUG.md`).

## Next work, in order

P5, one batch at a time (`docs/P5_PLAN.md`): P5-01 .. P5-05 done;
P5-06 frontend/console/audio on it (opus), P5-07 and
P5-08 done, P5-09 remove Unicorn (sonnet; gated on D1 and on MP-01..03).

Multiplayer (`docs/MULTIPLAYER_PLAN.md`), before P5-09, order against P5-02..08 for the owner to choose: MP-01, MP-02 and MP-03 done.

## Other open items

* Game rows still `ported` (11, listed in `batches/P4-11.md`; the 20 multiplayer ones are verified since MP-01): movies
  `0x4580d4`, `0x458088`, `0x4581bc` (none plays in a scenario); the Korean and Japanese glyphs (six, no such font); `0x40f645`
  video mode switch; `0x4181a1` window procedure (the host calls it, no fixture).
* Giants' code no replay reaches: the type 0xd work states (a vehicle; needs a mission with one), the marker tiles of `0x407dd3`, about half of `0x44bc74`
  and a third of `0x45442c`.
* Speed: `docs/VALIDATION_SPEED.md`, "Next".
* Windows, unchecked: that the 512 MB guest heap (`alloc_zeroed`, `core::HostRam`; since P5-04 also the stack and the 19 MB F03 tail) is not committed and zeroed up front.
* Known: the synthetic difftest of `0x4925ff` (and `0x4925ba`) fails by 1 ulp in about 1 call of 100,000 (seed 2, call 72169): the emulator's host
  libm misrounds a `log10`; the port is right. Left failing on purpose. `fpatan` uses the own `atan2` since P5-07 (C21).
* `inventory/functions.csv`: 177 rows had an unquoted comma in their notes (fixed 2026-12-11, P4-11); keep notes quoted
  (`python3 -I tools/plan_batches.py status` and a `csv.DictWriter` round trip give the same bytes). Check with `csv.reader`: every row has 23 fields.
* CI cannot replay (no game data); macOS jobs sometimes never get a runner.
* Vendored Unicorn: `vendor/unicorn-engine-sys` (patched hook dispatch); its `README.rising-lands.md` says how to redo the patch.
* F04's queue cap relax (16 -> 50) waits on wave units leaving the guest records (`docs/FIXES.md`).
