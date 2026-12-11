# Where we left off (handoff)

Cold-start page: state, how to work, what comes next. Keep it short; details are in the batch files' Results and
the git log. Last updated 2026-12-11, after P4-08.

## State

* Phase P4 (host cut-over, `docs/P4_PLAN.md`). Done: P3, and P4-01 to P4-08. **Next: P4-09**, when the owner says go.
  P4-08's window check by the owner is still to do (steps in `batches/P4-08.md`).
* No game code runs emulated any more: the main loop is native and the whole game runs on one coroutine (`main_loop::win_main`). What is
  left is the C runtime's start-up and exit; the 8 stubs still reached are theirs.
* The guest's exit ends a frame, so a scenario that quits (`menu-quit`, `m01-quit`) compares what the shutdown left.
* `inventory/functions.csv` (`python3 -I tools/plan_batches.py status`): game region 1264 verified, 31 ported, 568 retired, 1 n/a; crt region 71 verified,
  31 ported, 45 retired, 124 todo (83 tagged `P4-CRT`, 41 `P3-CRT-cold`). `plan_batches.py next` hands out nothing: every `todo` row is tagged.
* 47 scenarios. `rl-tool validate all`: all replays identical, **0 difftest failures expected**, about 10 min on 12 threads
  (6.5 on 16). `rl-tool audio-hash all` identical.

## How to work (the owner's standing rules)

* **One P4 batch at a time, by one agent, then wait for the owner's go-ahead** before the next one. Claim, work and finish as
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
* Multiplayer: its rows ran only on the offline network, so they stay `ported`; report it as untested, do not wait for it.
  The crash when the session is lost (C15 in `docs/FIXES.md`) is left for when multiplayer is tested.
* Fix a reported mismatch right away unless it needs more ports. Unit tests for a port come after it is verified working.
* If a command is refused, do without it and say so.

## Tools

* Env: `RL_INSTALL=$HOME/development/rising-lands-re/original/INSTALHD`, `RL_DISC=$HOME/development/rising-lands-re/original`.
  `cargo build --release --workspace` before any replay: replays run `target/release/rising-lands`.
* Fixtures: `rl-tool capture --scenario NAME --out DIR ADDR...`, `rl-tool difftest --dir DIR`, then copy them into `local/fixtures`.
  Into `local/fixtures` itself, give every address in one call: a capture of one address wipes it.
* `rl-tool validate --ports A,B`: quick check while iterating (reads `local/replay/*/coverage.csv`, made by `rl-tool coverage`).
  `rl-tool coverage --native all` needs a `--work` of its own (say `local/replay-cov-native`), or it overwrites that index.
* Stack check: `rl-tool validate --esp-trace --no-difftest SCENARIO...`, then `tools/esp_trace_diff.py --new-pairs` (`docs/PORTING_GUIDE.md` §5).
* `rl-tool stubs all`: the import stubs still reached, and by whom. `rl-tool audio-hash all` after touching sound or shutdown.
* A function no scenario reaches: a short scenario that pokes what it needs and runs `call <addr> ..` from the debug
  console (`scenarios/m05-script-*.script`, `docs/re/DEBUG.md`).

## Next work, in order

| batch | what | depends on |
|---|---|---|
| **P4-09** | native entry point, the 83 `P4-CRT` rows; the start-up rows that run are in its file, the exit ones in P4-08's Result | P4-08 (done) |
| P4-10 | the 41 `P3-CRT-cold` rows and the 31 `ported` crt rows, by a synthetic difftest | P4-01 (done) |
| P4-11 | P4 exit check, writes the P5 batches | all |

The crt rows (P3-CRT-TAIL's triage), for P4-09 and P4-10:

* **`P4-CRT`** (83): entry `0x48d3c8`, `0x48fdff`, `0x48e7d7`, `0x48e8db`, init `0x48e564`..`0x48e609`, `0x4903a6`, `0x490806`, `0x490c04`,
  `0x4910bb`, `0x491100`, `0x49119a`, `0x49141c`, `0x4921dc` (FDIV check); exit and fatal error `0x48e921`, `0x4901f5`, `0x4903cd`..`0x49042a`,
  `0x490851`; signals and console handler `0x4905a9`..`0x4906da`; locks `0x490cba`..`0x490da3`; TLS and threads `0x490dc8`..`0x491050`,
  `0x491cf0`..`0x491e13`, `0x493549`..`0x4936c9`; stream table close `0x491211`/`0x491222`; `remove` `0x48ebf1`. Only the start-up path runs, once a run, and the exit in the two quit scenarios.
* **`P3-CRT-cold`** (41): the float formatter `0x490254` and its callees, strtod `0x490397`/`0x49190f`, `0x490208`, soft arctangent `0x492240`/`0x492c3b`,
  math-error dispatch `0x492440`.. and its stderr printer: ported routines call them as guest code, on paths no scenario runs.
* 31 `ported` crt rows, none run by a replay: scanf %c/%s/%[/%n/float, fputc, printf helpers, console, heap release, math error, soft fpatan.

## Other open items

* Game rows still `ported` (31): 20 multiplayer (above); movies
  `0x4580d4`, `0x458088`, `0x4581bc` (none plays in a scenario); the Korean and Japanese glyphs (six, no such font); `0x40f645`
  video mode switch; `0x4181a1` window procedure (the host calls it, no fixture).
* Giants' code no replay reaches: the type 0xd work states (a vehicle; needs a mission with one), the marker tiles of `0x407dd3`, about half of `0x44bc74`
  and a third of `0x45442c`.
* Speed: `docs/VALIDATION_SPEED.md`, "Next".
* Windows, unchecked: that the 512 MB guest heap (`alloc_zeroed`, `machine::HostRam`) is not committed and zeroed up front.
* Vendored Unicorn: `vendor/unicorn-engine-sys` (patched hook dispatch); its `README.rising-lands.md` says how to redo the patch.
* F04's queue cap relax (16 -> 50) waits on wave units leaving the guest records (`docs/FIXES.md`).
