# Where we left off (handoff)

Snapshot of the port's state and the next work, in order, so a new agent can pick up without the chat
history. Update this file when you finish a piece of work listed here. Last updated 2026-12-08 at the
speed work (`29cbaed`); development paused by the owner after that.

## State

* `inventory/functions.csv`, game region: 718 verified, 371 ported, 759 retired, 15 todo, 1 n/a;
  crt region: 59 verified, 43 ported, 44 retired, 125 todo.
  Count with `python3 -I tools/plan_batches.py status`.
* Last batch: P3-067 (`batches/P3-067.md`). `plan_batches.py next` hands out nothing more: every
  remaining `todo` row carries a batch tag (see the table below), so the planner skips it.
* Validation: `rl-tool validate all` about 6 min on 16 threads, all replays identical. Expected
  difftest failures (8): see "Difftest failures" below. Details and timings: `docs/VALIDATION_SPEED.md`.
* GitHub CI green on all four OSes up to `6b40694`; later pushes are watched, not awaited
  (`batches/README.md`, CI rule).

## How to work (decided by the owner, 2026-12-07/08)

* One batch agent at a time, straight to `master`, no PR (`batches/README.md` protocol table).
* A batch is done when `tools/ci-local.sh` passes and `rl-tool validate all` is clean. GitHub CI is
  not awaited; after each push, watch it in the background (`gh run watch <id> --exit-status`) and fix
  any Windows/macOS/ARM failure before marking the next batch done.
* While iterating use `rl-tool validate --ports A,B` (only the batch's difftests and the scenarios
  that reach its ports, stops at the first divergence). Run `rl-tool coverage all` once on a fresh
  machine first: `--ports` reads `local/replay/<scenario>/coverage.csv`.
* Stack check only for the scenarios reaching the batch: `rl-tool validate --esp-trace --no-difftest
  SCENARIO...` then `tools/esp_trace_diff.py` (`docs/PORTING_GUIDE.md` §5).
* Put `timeout` on long commands: a runaway difftest once ran 4 h. The difftest tool now stops a run
  after 64 host errors or failed guest calls (`MAX_HOST_ERRORS`, `crates/rl-game/src/difftest.rs`).
* Fix a reported mismatch right away unless it needs more ports or will resolve itself; say which.
* Each batch's Result has a timing table (understanding, coding, builds, capture, difftest, replays,
  ci-local) so the bottleneck stays visible.
* Env: `RL_INSTALL=$HOME/development/rising-lands-re/original/INSTALHD`,
  `RL_DISC=$HOME/development/rising-lands-re/original` (owner's machine). Build the whole workspace in
  release (`cargo build --release --workspace`) before any replay: replays run
  `target/release/rising-lands`.

## Next work, in order

To hand out a tagged row, clear its `batch` column and run `python3 -I tools/plan_batches.py next -n 1
--write`, or write a `batches/P3-NNN.md` by hand in the same format.

| # | what | functions | notes |
|---|---|---|---|
| 1 | INI loader | `0x474785` (P3-008 tag) | `GetPrivateProfileIntA/StringA` are rl-host services now. Porting it lets the difftests of `0x474beb` init_game and `0x418188` activate_if run; mark both `verified` when they pass. |
| 2 | animation clock | `0x45abb1` (P3-005 tag) | the `timeGetTime` service exists (`Win32::time_get_time`, already used in `sound.rs`, `misc/animation.rs`); the inventory note saying it is missing is stale. |
| 3 | DirectPlay #1 path | `0x46c9d3` (P3-007 tag) | `docs/YIELD_PLAN.md` D4; use the `rl_host::dplay` service like `0x46c9ac`. No multiplayer fixtures: replays only. |
| 4 | palette COM call | `0x43ee21` (P3-002 tag) | needs a host service for the DirectDraw palette method first (none in `crates/rl-host`). |
| 5 | giants | `0x407dd3` G01, `0x4268d4` G02, `0x44bc74` G04, `0x45442c` G05 | `batches/P3-G0*.md`; port when their callees are ported. `0x429278` G03 belongs with item 8. |
| 6 | verify `ported` rows | 371 rows | 53 note missing fixtures (no scenario reaches them, e.g. `units::spells::cast` 0x473510): need a scenario that reaches them, then capture. List with `python3 -I -c` over `functions.csv` (status `ported`, read `notes`). |
| 7 | difftest failures | see below | all wait on other work; re-check when that lands. |
| 8 | yield group (P4) | `0x460170`, `0x47c82c`, `0x42c868`, `0x46006c` wndproc, `0x429278`, `0x42c3e4`, `0x43ed0e`, `0x47500e` | message pumps and GetAsyncKeyState loops; port with the native main loop. `docs/YIELD_PLAN.md` D1-D3. |
| 9 | C runtime leftovers | 125 `crt` rows `todo` | all `P3-CRT*` batches are done; what is left is mostly internal to ported routines or start-up/handle code to retire at P4. Each `batches/P3-CRT*.md` Result lists its leftovers. `plan_batches.py status` shows the `crt` counts. |

## Difftest failures (expected, 8)

| addr | name | waits on |
|---|---|---|
| `0x416864` | `screen::draw_map_objects` | unported callees |
| `0x417698` | `screen::draw_frame` | unported callees |
| `0x418188` | `window::activate_if` | `0x474785` (item 1) |
| `0x474beb` | `startup::init_game` | `0x474785` (item 1) |
| `0x4281c7` | `buildings::pass::tick_pass` | unported callees |
| `0x456db5` | `units::census::recount` | `0x45442c` G05 |
| `0x4829c8` | `ai::planner::unit_event` (62/64) | unported AI handlers |
| `0x48aa04` | `sound::shut_down` | guest COM calls cannot run in a difftest; replays match |

## Other open items

* Speed: `docs/VALIDATION_SPEED.md` "Next" (run ports without stopping the emulator; snapshot-resume,
  which would also let `m04-trade`, `m05-ai-4min`, `m22-waves` be split).
* Windows memory, unchecked: the 512 MB guest heap is `alloc_zeroed` by `machine::HostRam` since the
  speed work. Check on Windows that it is not committed and zeroed up front (player-visible start-up
  cost and memory use).
* Vendored Unicorn: `vendor/unicorn-engine-sys` (x86 only, patched hook dispatch); how to redo the patch
  on an upgrade is in its `README.rising-lands.md`.
* `docs/YIELD_PLAN.md` X1: debug command to inject DirectPlay system messages, approved, not built.
* Multiplayer is untested (no LAN runs); report it as untested, do not block on it.
* `docs/FIXES.md` queue-cap relax (F04, 16 -> 50) waits on wave units leaving the guest records.
