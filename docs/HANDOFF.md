# Where we left off (handoff)

Snapshot of the port's state and the next work, in order, so a new agent can pick up without the chat
history. Update this file when you finish a piece of work listed here. Last updated 2026-12-10 at
P4-07d. Resumed 2026-12-09 for an overnight run (batch A, verification; see the
log below).

## State

* `inventory/functions.csv`, game region: 1233 verified, 37 ported, 568 retired, 25 todo (the 2 of P4-08 and the
  23 of P4-07e), 1 n/a;
  crt region: 71 verified, 31 ported, 45 retired, 124 todo (all tagged `P4-CRT` or `P3-CRT-cold`).
  Count with `python3 -I tools/plan_batches.py status`.
* Last batch: P3-067 (`batches/P3-067.md`). `plan_batches.py next` hands out nothing more: every
  remaining `todo` row carries a batch tag (see the table below), so the planner skips it.
* Validation: `rl-tool validate all` about 6.5 min on 16 threads, all replays identical. Expected
  difftest failures: none (see "Difftest failures" below). Details and timings: `docs/VALIDATION_SPEED.md`.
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
* `rl-tool audio-hash all` (4 min) checks that the mixer plays the same with ports on as off; run it after
  touching sound code (the state hash does not see sound buffers).
* `rl-tool stubs all` (2.6 min) lists the import stubs still reached and by whom (`local/replay/stubs.csv`).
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

**P4 (host cut-over) is under way (P4-01 to P4-07d done; next P4-07e, then P4-08)**: `docs/P4_PLAN.md` (owner questions first, batch order,
risks) and `batches/P4-01.md`..`P4-11.md`. Items 3, 4, 8 and 9 below are covered there. P4-01 (`rl-tool stubs`,
result in `batches/P4-01.md`) is done; the owner answered the questions (`docs/P4_PLAN.md`, Decisions). Ports that poll are `resumable` since P4-05: `docs/HYBRID.md` §7.

To hand out a tagged row, clear its `batch` column and run `python3 -I tools/plan_batches.py next -n 1
--write`, or write a `batches/P3-NNN.md` by hand in the same format.

The 191 functions of **P4-07a..e** (07a, 07b, 07c, 07d done 2026-12-10) are the AI script's (`RISING.RUL`), retired by P2-02 by mistake
(`batches/P4-AUDIT.md`). P4-08 is independent of them; they come first because the AI scenarios then run no guest code
but the main loop, which is P4-08's own check. `rl-tool coverage --native all`: give it `--work
local/replay-cov-native`, or it overwrites the index `validate --ports` reads.

| # | what | functions | notes |
|---|---|---|---|
| 1 | INI loader | done 2026-12-09 (`0x474785`, `sections::load_ini`) | `init_game` and `activate_if` difftests pass; both verified. |
| 2 | animation clock | done 2026-12-09 (`0x45abb1`, `misc::animation::frames_elapsed`) | verified. |
| 3 | DirectPlay #1 path | done 2026-12-10 (P4-04: `0x46c9d3`, `multiplayer::session::create_object`) | verified. X1 (`dp` debug command) built. |
| 4 | palette COM call | done 2026-12-09 (P4-02: `0x43ee21`, `video::flip_to_gdi`) | verified. |
| 5 | giants | done 2026-12-09 (G01, G02, G04, G05) | `0x429278` G03: done 2026-12-10 (P4-06). Replays now reach G02 `0x4268d4` 6247 of 6388 bytes and G01 `0x407dd3` 14805 of 30408 (`m01-kinds`: every building kind, sites rising, collapses), G04 `0x44bc74` 4375 of 9956 (`m01-work`: gatherer types 5, 6, 7), G05 `0x45442c` 6476 of 10260 (`m01-flee`, P3-COVER3). Still unreached: type 0xd work states (a vehicle: spawned in mission 1 the original faults in its sound; needs a mission with vehicles), G01 marker tiles. |
| 6 | verify `ported` rows | done 2026-12-09 for 105 + 13 (P3-COVER), then 198 more (P3-COVER2: 86 the replays already ran, 97 by `m01-lists`, 15 by `m01-free`), then 8 more (P3-COVER3: `0x401040` fixed, six file paths by `m01-files`, `0x46c08c` by `m01-win`), then 5 sound rows (P4-03, `menu-sound`); 37 `ported` left | left: 20 multiplayer/DirectPlay rows (all run offline by `mp-lobby` and `mp-game` since P4-04; 16 have fixtures and pass their difftest; they stay `ported` until two real peers are tried); the shutdown path `0x474f8c`, `0x41819c`, `0x40f589`, `0x43f68c` (only the main loop's exit runs it, and Sair leaves through another path; calling it frees the DirectDraw objects the menu still uses); movies `0x4580d4`, `0x458088`, `0x4581bc`, `0x469b85`-callers (no movie plays); Korean/Japanese glyphs (no such font); `0x40f645` video mode switch. `call` takes stack values and `esi=`/`edi=`; `str <addr> <text>` writes a path for it. Mission 1 is won by script in `m01-win` (storage in the zone, stock 100, Enter). |
| 7 | difftest failures | see below | all wait on other work; re-check when that lands. |
| 8 | yield group (P4) | `0x460170`, `0x46006c` wndproc, `0x47500e` | message pumps; port with the native main loop (P4-08). `0x42c868`, `0x42c3e4`, `0x43ed0e` done in P4-07. `docs/YIELD_PLAN.md` D1-D3. |
| 9 | C runtime leftovers | triaged 2026-12-09 (P3-CRT-TAIL) | With all ports on, the only `crt` guest code that runs is the start-up path (once per run; `rl-tool coverage --native all`). 124 `todo` rows tagged: **`P4-CRT`** (83): entry `0x48d3c8`, `0x48fdff`, `0x48e7d7`, `0x48e8db`, init `0x48e564`..`0x48e609`, `0x4903a6`, `0x490806`, `0x490c04`, `0x4910bb`, `0x491100`, `0x49119a`, `0x49141c`, `0x4921dc` (FDIV check); exit/fatal error `0x48e921`, `0x4901f5`, `0x4903cd`..`0x49042a`, `0x490851`; signals/console handler `0x4905a9`..`0x4906da`; locks `0x490cba`..`0x490da3`; TLS/threads `0x490dc8`..`0x491050`, `0x491cf0`..`0x491e13`, `0x493549`..`0x4936c9`; stream table close `0x491211`/`0x491222`; `remove` `0x48ebf1`. Retire or replace them with the native entry point. **`P3-CRT-cold`** (41): the float formatter `0x490254` and its callees, strtod `0x490397`/`0x49190f`, `0x490208`, soft arctangent `0x492240`/`0x492c3b`, math-error dispatch `0x492440`.. and its stderr printer: ported routines still call them as guest code, but on paths no scenario runs; port each with a scenario that reaches it. 31 `ported` crt rows left: none runs in any replay (scanf %c/%s/%[/%n/float, fputc, printf helpers, console, heap release, math error, soft fpatan). |

## Difftest failures (expected, 0)

None. The last one, `0x4829c8` `ai::planner::unit_event`, was a port bug (event 0x4a lost ECX), fixed in P4-07a.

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

## Log of the overnight run (2026-12-09)

* Batch A: `0x474785` INI loader and `0x45abb1` frame clock ported (`0527a1d`); `init_game` and
  `activate_if` now pass. `validate all`: 6 expected difftest failures, both replays pass, `ci-local` green.
* Fixed `rl-hybrid` spike test `rng_hook_matches_the_guest_function` (`b389249`): it failed on master since
  `7085e3c`, because it called `emu_start` where the port hook now needs `native::emu_run`.
* 105 `ported` rows the replays run were marked `verified` (no code change).
* Skipped items 3 and 4 (COM calls, no way to verify yet). Next: the giants (item 5).
* Giants (item 5) not started: `batches/README.md` assigns giants to opus, and the overnight run was on Haiku.
  Remaining todo rows are all giants (G01-G05), P4 yield functions, or COM calls (items 3 and 4).
* P3-G04: giant `0x44bc74` ported as `units::work::step` (verified: difftest 64/64, six replays reach it,
  ESP trace clean); `validate all` shows only the 6 expected difftest failures, `ci-local` green.
* P3-G05: giant `0x45442c` ported as `units::unit_step::step` (verified: difftest 64/64, all 25 replays
  identical, ESP trace clean); `0x456db5` `census::recount` now passes its difftest (64/64) and is verified.
* P3-G02: giant `0x4268d4` ported as `buildings::kind_step::step` (verified: difftest 64/64, all 25
  replays identical, ESP trace clean); `0x4281c7` `tick_pass` now passes its difftest (64/64) and is
  verified, after `occupied_centre` leaves its locals as stack residue. Fixtures and replays reach
  only kinds 1-4: the turrets (0xa, 0xb) and kinds 5-8, 0xc, 0x11-0x14 are checked by reading only.
* P3-G01: giant `0x407dd3` ported as `buildings::tile_sprites::draw` (verified: difftest 8192/8192 and
  249835/249835 on denser fixtures, all 25 replays identical, ESP trace clean). Replays did not hash the
  screen then (they do since P2-06d), so only fixtures checked its pixels; they reach every picture finished with a unit, not the shake,
  marker tiles or most build phases (9509 of 30408 bytes run in replays). `0x416864`
  `draw_map_objects` now passes (64/64) and is verified; `draw_frame` now reads `anim_tick` as a word,
  as the original does (63/64).
* P3-COVER: scenarios `m01-kinds` and `m01-work` (2600 frames each) raise replay coverage of G02 776 -> 6247, G01 9509 -> 14805, G04 3619 -> 4375, G05 3218 -> 3276 bytes; 13 `ported` rows verified. Their fixtures (`capture --out`) found four bugs, fixed: `step_level` 0x420d3a and `kind_step` kind 0xc read fields the original skips, `frame_effect` 0x425100 read its stack words eagerly, `free_tile_or_base`/`free_tile` 0x41d570/0x41d74f read the stale word at the wrong stack offset (it lands in the upper half of the returned tile). `validate all`: 27 scenarios identical, the 3 expected difftest failures, 375 s (was 346 s).
* P3-COVER2: 198 `ported` rows verified (86 the replays already ran: the earlier pass misparsed the CSV's quoted names; 97 by new scenario `m01-lists`, 15 by `m01-free`). Fixtures found 18 port errors, fixed: the list scans 0x4721f9-0x474169 (eager list reads, AL-only returns, flags), cast 0x473510 section 2 effect tile, eager reads in tile_sprite, train_step, take_marker_share, target_in_range, find_free_tile (stack argument), corner_tile, present (tick byte), send_group_unit's frame 4 bytes low, faces_target flags. `validate all`: 29 scenarios identical, the 3 expected difftest failures, 394 s (was 375 s).
* P2-06d: lockstep screen hash. Each `.hashes` line is now `<state> <screen>`; the screen hash covers the
  primary surface's pixels and its palette's colours (not the entries' flags byte: `set_palette` 0x43ee31
  leaves it as stack residue, which differs with ports on). `RL_EXPECT_HASHES` and `replay` say which hash
  diverged; `replay --compare` writes both screens as PPM under `local/replay/NAME/`. All scenarios
  re-recorded: state columns equal the old hashes, `.rec` unchanged. No drawing-port bug found (all 29
  replays identical with ports on; a deliberately broken `present` is caught at frame 1). Cost <1% a run;
  `validate all` 381 s (was 395 s), the 3 expected difftest failures.
* P3-COVER3: 8 `ported` rows verified. `draw_building_info` 0x401040 fixed (stale size words under its text calls, as `hud_unit_info`); `open_map_dialog` 0x4408c8 called its imports through the stub read from the import slot, now through the thunks (a difftest answers those). New debug command `str`. Scenarios `m01-files` (file paths, 700 frames), `m01-win` (mission 1 won, 894), `m01-flee` (unit step states, 1100; G05 replay coverage 3480 -> 6476 bytes). `validate all`: 32 scenarios identical, the 3 expected difftest failures, 407 s (was 381 s); `ci-local` green.
* P3-CRT-TAIL: `crt` triage. 1 row retired (`0x48ea8e`, inlined in its verified caller's port), 0 to port (no `todo` crt row runs from guest code with ports on, besides start-up), 83 tagged `P4-CRT`, 41 `P3-CRT-cold`; 12 `ported` crt rows verified (atoi, strcmp, stricmp, strncpy, fill, fill_dwords, tolower, strstr, four heap helpers; fixtures from all scenarios, all pass). `validate all`: 32 scenarios identical, the 3 expected difftest failures, 411 s; `ci-local` green.
* P4-PLAN: P4 drafted for the owner's review: `docs/P4_PLAN.md` (7 open questions), 11 batch files
  `batches/P4-01.md`..`P4-11.md`, Index rows. Planning only, no code change.
* P4-01: `rl-tool stubs` census (`RL_STUBS`). Win32 stubs reached from native code: 410 -> 0 (`ShowCursor`, `DefWindowProcA`, `GetCurrentProcessId` and the other thunk calls of ported code now use `ctx.host().win32`). Left: DirectDraw 340 028 and DirectSound 7 126 native COM calls (P4-02/03), guest callers `0x47c82c`, `0x429278`, `0x42c868`, `0x460170`, `0x47500e` and crt start-up. `validate all`: the 3 expected difftest failures, replays identical (no re-record), 404 s; `ci-local` green.
* P4-02: DirectDraw is a host service (`rl_host::ddraw`, `ctx.host().ddraw`); DirectDraw calls from native code 340 028 -> 0. `0x43ee21` ported (ALT+TAB's `FlipToGDISurface`) with scenario `menu-alt-tab`. `draw_frame` 0x417698 passes (its stray reads were stack residue read by `text_width`, not COM). `validate all`: 33 scenarios identical, 2 expected difftest failures, 410 s (was 413 s); `ci-local` green.
* P4-03: DirectSound is a host service (`rl_host::dsound`, `ctx.host().dsound`); DirectSound calls from native code 7 126 -> 0. `sound::shut_down` passes; 5 sound rows verified (scenario `menu-sound`). `rl-tool audio-hash` (`RL_AUDIO_HASH`): the mixer plays the same with ports on as off in all 34 scenarios. Fixed: with ports on the hammer and speech volume sliders (F16) did nothing. `validate all`: 34 scenarios identical, 1 expected difftest failure, 405 s (was 410 s); `ci-local` green.
* P4-04: DirectPlay is a host service (`rl_host::dplay`, `ctx.host().dplay`); `port::com` is gone. `0x46c9d3` verified. X1: `dp` debug command. Scenarios `mp-lobby`, `mp-game` (36 in all); lockstep runs open no socket. Two-peer play untested. Known original crash, not fixed: the session lost during a multiplayer game (`batches/P4-04.md`).
* P4-05: resumable ports (`docs/HYBRID.md` §7): a port that polls runs on a stackful coroutine (`corosensei`), suspended between steps. `0x47c82c` (movie player) verified on it; movies are a host service; no DirectDraw or MCI stub is reached any more. `validate all`: 36 scenarios identical, none re-recorded, the 1 expected difftest failure, 418 s.
* P4-06: giant `0x429278` (G03, the input handler) ported as `input::handle`, resumable, verified; scenarios `m01-input` and `m01-keys` raise its replay coverage 3673 -> 12332 of 12444 bytes. Guest `GetAsyncKeyState` polls from it 600 991 -> 0. `validate all`: 38 scenarios identical, no old one re-recorded, the 1 expected difftest failure; `ci-local` green.
* P4-07: `0x43ed0e` (`video::credits_step`), `0x42c3e4` (`menu::choose`) and the game tick `0x42c868` (`tick::run`, resumable) ported, verified; scenarios `m01-screens`, `mp-menus`. The stubs reached are now only the main loop's and the C runtime's start-up. Found: 167 game functions, mostly `retired` AI handlers, still run emulated in the AI scenarios (batch file). `validate all`: 40 scenarios identical, no old one re-recorded, the 1 expected difftest failure; `ci-local` green.
* P4-AUDIT: of the 759 retired game functions 191 are reachable (140 run in the AI scenarios): the AI script `RISING.RUL` calls functions by name, through the symbol file `RISING.SBL`, so the exe holds no pointer to them. Set back to `todo` as P4-07a..e; `tools/inventory.py` now reads the script (`tools/script_nodes.py`). No code change.
* P4-07a: 44 AI script steps (arithmetic, clans and alliances, waits, town counters; `ai::steps`, `ai::town`) ported and verified, and the `unit_event` ECX fix (difftest 64/64; 0 expected failures left). New scenario `m05-script-a` (steps called from the debug console with a poked argument block) reaches the 17 that no scenario ran. `validate all`: 41 scenarios identical, no old one re-recorded, 541 s difftest, 9 min in all; ESP trace clean (`m04-trade`, `m05-script-a`). Names: the script's, in English; 31 more unnamed rows named.
* P4-07b: 51 AI script functions (building sites, buildings, research; `ai::ghosts`, `ai::scans`, `ai::building_steps`) ported and verified. New scenario `m05-script-b` (steps and helpers called from the debug console) reaches the 10 that no scenario ran. `validate all`: 42 scenarios identical, no old one re-recorded, 532 s, 0 difftest failures; ESP trace clean (`m04-trade`, `m05-script-b`). Quirk kept: `will_know_building` always answers -1 (original).
* P4-07c: 39 AI script functions (squads; `ai::squad_moves`, `ai::squad_steps`) ported and verified. New scenario `m05-script-c` reaches the 5 that no scenario ran. `validate all`: 43 scenarios identical, no old one re-recorded, 556 s, 0 difftest failures; ESP trace clean (`m04-trade`, `m05-ai-4min`, `m05-script-c`).
* P4-07d: 34 AI script functions (resources: fields, mines, scrap; `ai::resource_steps`) ported and verified. New scenario `m05-script-d` reaches the 10 that no scenario ran. `validate all`: 44 scenarios identical, no old one re-recorded, 522 s on 12 threads, 0 difftest failures; ESP trace clean (`m04-trade`, `m05-ai-4min`, `m05-script-d`). Fixed the missing frame of `units::gather::group_command`.
