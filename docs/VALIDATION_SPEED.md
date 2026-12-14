# Validation speed (P-SPEED)

> History: measured with the emulator, which P5-09 removed (tag `emu-final`). Today `rl-tool validate all` is the
> difftest and two replays of each scenario on the flat machine.

How long the three batch checks take, where the time goes, and what was changed. Measured on the
16-core / 30 GB machine while another agent was porting a batch on the same CPU (load average 5-11),
so absolute numbers are noisy. The `validate` numbers were taken on master `bb86c68` with the machine
otherwise idle; the "before" replay numbers were under load, so part of that gain is the idle machine.

## Before and after

| check | before | after | how |
|---|---|---|---|
| `rl-tool difftest` (558 ports, 17 241 fixtures, 7.7 GB) | 1018 s, 1 core, 2.9 GB | **34 s**, 9 cores used, 6.7 GB | parallel fixtures + paged replay memory |
| `rl-tool replay all` (25 scenarios) | 454-510 s (`-j 4`, `RL_ESP_TRACE=1`) | done at 363 s inside `validate` | `-j` = cores, longest scenario first |
| `rl-tool replay --native none --twice all` | 542 s (`-j 4`) | done at 436 s inside `validate` | same; ESP trace only with `--esp-trace` |
| all three, one after the other | ~2000 s (~33 min) | | |
| `rl-tool validate` (all three on one pool) | | **446 s (7.4 min)**, 16 threads, 4.8 GB peak | new command |

The difftest output is byte-identical to the old one (`cmp` of the full run, failures included).
Replay results are the same lines in the same order.

## Where the time goes

**Difftest.** It ran one fixture at a time on one core. Most of the CPU went into the replay memory,
a `BTreeMap<u32, u8>` per byte of the read and write sets: ten fixtures are 200-630 MB (map passes,
`0x42ee1c` number_regions and `0x46c2cf` load_mission_map), and those two ports alone took 120 s and
2.9 GB. Reading and parsing the files is small (0.7 s for the largest).

**Replay.** Each scenario is one game process, CPU-bound on one core (~55 MB at start, 1.3 GB at
the end of `m01-5min`). Runs went four at a time, in name order. Per-scenario times (`replay all`,
`-j 4`): 22-66 s for the short ones, then `m03-research` 91, `m01-overlay` 106, `m01-thief` 135,
`m22-waves` 154, `m05-ai-4min` 181, `m04-trade` 186, `m01-5min` 238. Total CPU is ~1800 s per
pass over the 25 scenarios, so 16 cores bring a pass down to the longest scenario (~170-240 s).

Inside one run (`m01-5min`, 6000 frames, alone on a core):

| run | time |
|---|---|
| `RL_NATIVE=none`, no hashes | 84 s |
| `RL_NATIVE=all`, no hashes | 148-166 s |
| `RL_NATIVE=all` + `RL_HASHES` | 180-196 s (hashing ~+30 s, 18%) |
| `RL_NATIVE=all` + `RL_ESP_TRACE=1` | +6 s (3%) |
| `RL_NATIVE=none` + `RL_ESP_TRACE=1` | **444 s** (5.3x) |

* **Port calls are expensive.** With every port on the game is *slower* than the plain emulator:
  `m01-5min` makes 24.2 million port calls, ~2.6 us each of overhead. Each one is a Unicorn code
  hook that stops the CPU, runs the Rust and restarts `emu_start`; and Unicorn's
  `helper_uc_tracecode` walks the *whole* list of code hooks (~560, one per port) for every hooked
  instruction, until a hook stops the CPU. Installing the hooks hottest-first (from
  `RL_NATIVE_LOG=1` counts) ran `m01-5min` in 156 s, address order (today) 180 s, coldest-first
  240 s: the walk alone is worth tens of seconds per long scenario.
* **ESP trace in `none` mode** adds a non-stopping hook per port, so every traced call walks all
  ~560 hooks: 5.3x slower. In `all` mode it costs 3%. Only turn it on for the ESP check.
* **State hashing** (`RL_HASHES`, FNV-1a over every hashed range each frame) is ~18% of a run
  (since cut, step 3 of round 2; the screen hash adds <1%).

## What changed (branch `speed/validation`)

* `rl-tool difftest -j N` (default: one thread per core). Every (port, fixture) is one work item,
  largest file first so the big map fixtures do not finish last; results are printed in port and
  fixture order, exactly as before. A memory budget lets at most 2 GiB of fixture files (≥ 32 MiB
  each) run at once, so 16 threads on the 600 MB fixtures cannot exhaust RAM.
* `rl_game::difftest` keeps the replay memory in a paged `ByteMap` (4 KiB pages + presence bitmap,
  hash-indexed) with the same contents and ordered keys as the old `BTreeMap<u32, u8>`; a
  randomised unit test checks it against a `BTreeMap`. 3.3x less CPU overall.
* `replay`, `record` and `coverage` default to `-j` = cores (was 4) and start the scenarios with
  the most recorded frames first; output order is unchanged. `capture` keeps `-j 4` (its shard
  count, and so its cache directories, follow `-j`).
* `rl-tool validate [NAME...|all]`: the difftest of every port, `replay --native all` and
  `replay --native none --twice`, as one queue on one pool of `-j` threads: game runs first,
  longest first, then difftest fixtures fill the cores while the last runs finish. It prints each
  check's usual output, then one summary line per check with its wall time and pass/FAIL, and exits
  non-zero if any fails. Runs are tagged `all`, `none-run0`, `none-run1` in `--work`, so the ESP
  check reads `user-all/esp_trace.txt` against `user-none-run0/esp_trace.txt`. `--no-difftest`,
  `--no-replay`, `--no-twice` drop a check.

A deliberately broken port is still caught: with `fog_tile_sprite` (`0x40fd95`) masking the fog byte
with `0x7` instead of `0xf`, every scenario of `validate` diverged at frame 1. Its difftest still
passed 64/64: the 64 sampled fixtures never have bit 3 of the fog byte set. That is a fixture
sampling gap, not a speed change; the replays are the check that catches it.

On master `bb86c68` the difftest inside `validate` fails exactly the seven ports already listed as
blocked by unported callees or COM calls (`draw_map_objects`, `draw_frame`, `activate_if`,
`tick_pass`, `recount`, `unit_event`, `sound::shut_down`).

## Round 2 (master after `6496953`)

Measured on the same machine, otherwise idle. It is an 8-core Ryzen 7 5700G with SMT (16
threads), so a game run alone on a core is about twice as fast as one of sixteen at once. A full
`validate all` is bound by total CPU (~108 CPU-minutes over 16 threads), not by its longest run:
anything that cuts CPU in every run shows up in it, while splitting long scenarios mostly helps the
selective runs. Altogether `validate all` went from 453 s to 358 s (-21%), 112 to 88 CPU-minutes,
with the same results: every replay identical and the same difftest failures (`0x416864`,
`0x417698`, `0x418188`, `0x4281c7`, `0x456db5`, `0x474beb`, `0x4829c8`, `0x48aa04`). After each
step, `fog_tile_sprite` (`0x40fd95`) with its fog byte masked with `0x7` instead of `0xf` still made
every scenario that runs it diverge (at frame 308).

| step | `m01-5min` alone | `validate all` | commit |
|---|---|---|---|
| before (`6496953`) | `all` 166 s, `none` 107 s, `none` + ESP trace 500 s | 453 s (112 CPU-min) | |
| 1. Unicorn without the hook walk | `all` 148 s, `none` 106 s, `none` + ESP trace 129 s | 431 s (108 CPU-min) | `814bf0b` |
| 2. ESP trace only on request | `none` + ESP trace 129 s (was 500 s) | unchanged (trace off) | `e0da6b1` |
| 3. Cheaper state hash, read in place | `all` 128 s, `none` 88 s | 394 s (97 CPU-min) | `0933e3f` |
| 4. `validate --ports`, runs stop at the first divergence | a broken port: 11 s instead of minutes | 394 s when all pass (same work) | `6b40694` |
| 5. Shorter scenarios, same coverage | longest now `m04-trade` 134 s (`all`, 8 at once) | **358 s (88 CPU-min)** | `7f5b9db` |

**1. Fewer hook walks.** Unicorn is vendored in `vendor/unicorn-engine-sys` (x86 target only, so
the copy is 7 MB) with one patch, described in its `README.rising-lands.md`: when exactly one live
code hook covers a hooked instruction, the translated block calls that hook directly, and falls back
to the walk if any code or block hook was added or deleted since the block was translated. Same
hooks called in the same order, so the results are identical. `m01-5min` with every port: 166 to
148 s (-11%); `none` with the ESP trace, where every traced address walked ~560 hooks: 500 to 129 s.
What is left of the port-call overhead is the stop and restart of `emu_start` per call, not the
walk. `check-no-assets.sh` lets the vendored `setjmp-wrapper-win32.asm` through (Windows builds
need it).

**2. ESP trace off unless asked for.** Already so: nothing in the repo or the shell profile exports
`RL_ESP_TRACE`, `replay` and `record` pass on the caller's environment only, and `validate` sets
`RL_ESP_TRACE=0` for every run unless `--esp-trace` (then `1` for `all` and `none-run0` only). With
step 1 the trace costs ~20% on a `none` run instead of 5x, so `validate --esp-trace` is now cheap
too (`m01-calls`: 31 s with or without it). `validate` orders runs by the new relative costs.

**3. Cheaper state hash.** Measured first: a frame of `m01-5min` hashes ~16.6 MB in ~25 600 ranges
(the live heap blocks), 5.2 ms a frame, 31 s of the 110 s run: 1.9 ms copying every range out of
Unicorn (`mem_read`) and 3.3 ms of FNV-1a, whose one multiply chain does 8 bytes per ~4 cycles.
Unicorn has no dirty-page tracking to skip unchanged pages, so instead:
* the image and the 512 MB heap are host memory handed to Unicorn (`mem_map_ptr`,
  `machine::HostRam`), so the hash reads ranges in place, without the copy;
* `lockstep::hash_range`: per range, address and length, then the bytes as little-endian words over
  four independent xor-multiply-rotate lanes, folded together. Each step is a bijection of its lane,
  so a single changed word always changes the hash; pure integer arithmetic, the same on every OS
  and CPU (a unit test pins two values, cross-checked with a Python version of it).
`m01-5min` `none` 106 to 88 s, `all` 148 to 128 s. Every `scenarios/*.hashes` was re-recorded with
`rl-tool record all` (every port off); the `.rec` files came out byte-identical, and the new
`m01-5min.hashes` equals an independent `replay --native none` run's. Old hashes do not match any
frame of the new ones, so a stale file fails at frame 1. File hashes in `.rec` (FNV-1a of each
opened file) are unchanged.

**4. Smarter selection.** `rl-tool validate --ports A,B,..` is the check to run while porting: the
difftest of those ports only (fixtures first, they fail fastest), then `replay --native all` of only
the scenarios whose coverage (`<work>/<scenario>/coverage.csv`, from `rl-tool coverage all`) has a
block holding one of the ports' addresses (a scenario without a coverage file is replayed anyway,
with a note), no `none` runs (they do not involve ports), and nothing new starts once any item has
failed. Every game run of `validate`, quick or full, now gets `RL_EXPECT_HASHES` and stops after
its first frame whose hash differs, so a broken port costs seconds, not the rest of the scenario.
`docs/PORTING_GUIDE.md` §5 says to iterate with `--ports` and to finish with `validate all`.
* `--ports 0x41cec4,0x41a65c` (two ports, two scenarios): 124 s, bound by `m04-trade`.
* `--ports 0x40fd95` (`fog_tile_sprite`, which every scenario runs): 196 s for all 25 `all` runs.
* The same with the fog mask broken: every scenario that ran stopped at frame 308, 11 s in total.
Of the 964 ports, 374 are run by every scenario and 196 by none; 161 by exactly one.

**5. Shorter scenarios.** There is no snapshot-resume, so every piece of a split scenario has to
play from the start; a split only pays where the end of a scenario adds nothing. Measured by
replaying a recording cut at 25-95% of its frames (`end N` in a copy of the `.rec`) under
`rl-tool coverage` and comparing the union over all scenarios, per function, in covered code bytes:
* `m01-5min` (6000 frames) reached nothing more than its first 33%; it is now `m01-build`, 2700
  frames (all its scripted input). `m01-thief` 4000 to 2600 (nothing past 60%), `m03-research` 5000
  to 3000 (60%), `m04-diplomacy` 4000 to 2600 (40%). Each re-recorded with every port off: the new
  hashes are exactly the first N of the old ones, the `.rec` files differ only in their `end` line.
* After: the union of all scenarios reaches the same 17 556 blocks, the same 1294 functions and the
  same 297 098 code bytes as before (and `rl-tool coverage all` gives the same 1183 functions, 50.8%).
* `m04-trade`, `m05-ai-4min` and `m22-waves` could not be cut: AI and wave behaviour that only
  happens late in a mission (the last 5-20% of each) is code no other scenario reaches. Tried: trade 1
  and trade 2 of `m04-trade` as two recordings (the delivery wait counters `0x4e2940` poked to end
  trade 2 early) lost 11 AI and pathing functions' bytes; `m05-ai-4min` with its second AI round
  moved earlier lost the same as a plain cut; `m22-waves` with the wave intervals (`0x50a9d4` + 12n)
  poked to a quarter brought no wave earlier. These three now set the floor (110-134 s for an `all`
  run, 8 at once), which only matters for `--ports` runs that select them; a full `validate` is
  bound by CPU.
Per-scenario `replay --native all`, 8 at once, before and after: `m01-5min` 146 s / `m01-build` 63 s,
`m01-thief` 99 / 63, `m03-research` 64 / 60, `m04-diplomacy` 26 / 23; total frames per pass 60 300
to 52 200.

## Screen hash (P2-06d)

Each frame now also hashes the primary surface (800x600 bytes) and its palette's colours
(`lockstep::screen_hash`, `hash_range` in place). `m01-build` `none` alone, old against new binary:
41.8 against 42.0 s over 2700 frames, ~0.06 ms a frame (<1%). `validate all`: 395 s before, 381 s
after (noise; same results).

## Next, by gain / effort

1. **Port calls without stopping the emulator.** What is left of the `all`/`none` gap (128 vs 88 s
   on the old `m01-5min`) is the stop and restart of `emu_start` per port call (~24 million calls).
   Running the port inside the hook (no stop) would need the nested-call and yield paths reworked.
2. **Snapshot-resume** for the lockstep: start a replay from a saved emulator state, so the long
   AI scenarios (`m04-trade`, `m05-ai-4min`, `m22-waves`) can be split into pieces that do not
   replay the start. It needs a state format and recordings keyed to it.
