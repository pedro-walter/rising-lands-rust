# Validation speed (P-SPEED)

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
* **State hashing** (`RL_HASHES`, FNV-1a over every hashed range each frame) is ~18% of a run.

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

## Next, by gain / effort

1. **Fewer hook walks (big gain, medium effort).** Every port call walks Unicorn's whole code-hook
   list. Options: (a) install natives hottest-first from a call-count profile (measured −13% on
   `m01-5min`; needs a committed or adaptive hot list, order does not change behaviour since each
   address has one native hook); (b) patch `unicorn-engine-sys` so the translator passes the
   matching hook to `helper_uc_tracecode` instead of the hook index (removes the walk: expect
   `all` runs to drop from ~1.8x to ~1.1-1.2x of `none`, i.e. 30-40% off every `replay all`).
2. **Turn `RL_ESP_TRACE` off by default for `none` runs** (it is off unless set; just don't export it
   globally: 5x on `--native none`).
3. **Cheaper state hash (medium gain, needs re-recording).** 18% of a run. A hash that can skip
   unchanged pages (dirty tracking, per-page hashes combined) or a faster wide hash would change
   every `scenarios/*.hashes`, so it needs the owner's go-ahead and a re-record.
4. **Smarter selection (big gain for a batch, low effort).** A batch only needs the difftest of its
   own ports (already the guide's advice) and the replays whose coverage includes them
   (`local/replay/coverage-functions.csv`); the full `validate` stays for the final check.
5. **Split the longest scenarios.** `m01-5min`, `m05-ai-4min`, `m04-trade` bound a parallel pass
   (~170-240 s). Re-recording them as shorter pieces (or snapshot-resume, which the lockstep does
   not support yet) would cut the critical path, at the cost of new recordings.
