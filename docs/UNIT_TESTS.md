# Unit test coverage (UT batches)

Goal (owner, 2026-12-18): **workspace line coverage over 90%** (`cargo llvm-cov --workspace`) before P6 is planned.
**Reached on 2026-12-22: 98.2%** (67,058 lines, 1,202 uncovered; 98.2% without the inline test modules too). `tools/ci-local.sh --coverage`
fails under 90%.
Baseline on 2026-12-18: 62.3% by hand (39,046 of 62,698 lines), 817 tests; 65.0% (63,144 lines, 22,077 uncovered) as `tools/coverage.sh` measured it after UT-16, the figures in the table below. Batches `UT-01` .. `UT-20`, one at a time, as
`batches/README.md` says. The replays and the difftest stay the oracle of the game's behaviour; these tests are
what survives when P6 moves a subsystem off the original memory layout.

## How to write the tests

* **Synthetic memory only.** `rl_game::port::testing::FlatBackend` (`::default()` or `::new(flat)`) gives a `Ctx` over a
  `Flat`. No game data, fixture or exe in a test: CI has none and the repo is public.
* **Through the named accessors, never raw addresses.** Use `crate::layout::*` globals and the record views
  (`StockEntry::at(..)`, unit and building records). When P6 moves a subsystem, only the accessors change and
  the tests keep checking the same behaviour. If no accessor exists for a field you need, add one next to its
  siblings in `layout/` (a test-only change, no behaviour change).
* **Every test asserts something.** Running code only to raise the coverage counts as no test: check the result
  (memory through accessors, pixels with `port::testing::drawn`, a freed block with `ctx.host().heap.size(p)`,
  a return value). For drawing code, set up the one-pixel sprites of `port::testing::sprite_screen` and compare
  `drawn(&ctx)` with the pixels you expect, including `[]` for the cases that draw nothing. A test that truly can
  only check that nothing panics (a sweep for arithmetic panics in debug builds, behaviour that depends on the
  machine) says so in its body: `// no-assert: <reason>`. `tools/test_lint.py` (in `tools/ci-local.sh`) fails on
  any test without an assertion or that comment.
* **Tables the game loads from the exe are zero in synthetic memory**: the character classes (`crt::string::CTYPE`),
  the digit tables of `utoa` and `printf` (`crt::string::UTOA_DIGITS`, `0x4912f5`), the sprite table, text tables.
  Code that reads them silently does something else (a `%d` prints nothing, `atoi` reads 0). Write the part the
  test needs (see `campaign`'s `a_new_save_name_reads_the_numbered_save_names_of_its_mission`) instead of
  dropping the case.
* **Raw writes to game data are reported**: `tools/test_lint.py` warns about new `wr8/wr16/wr32` with a literal
  address in the exe's data range (`0x48_0000`-`0x53_ffff`); use or add the accessor. Synthetic scratch memory
  elsewhere (`0x40_0000 + ...`, `0x60_0000 + ...`) is fine.
* **Name tests by behaviour** (`take_floors_amount_and_theft_floor_separately`), one test per branch group, with a
  short comment where the reason for an expected value is not obvious. The test module sits at the end of the file
  (`#[cfg(test)] mod tests`); a large one may go in a sibling `tests.rs` of the module.
* **Expected values come from what the port does and the `docs/re/` notes**: the port is verified against the original
  (difftest and replays). If a test disagrees with the port, do not change the port: check it with
  `rl-tool validate --ports <addr>` (needs `local/fixtures`). If the port passes, the test is wrong. If you believe
  the port is wrong anyway, write it in Result and leave the test out.
* **No change of game behaviour.** In `rl-game`, only test code, accessors and visibility (`pub(crate)`) change. If any
  non-test `rl-game` line changes, run `rl-tool validate all` before the done push. Host crates (`rl-platform`,
  `rl-net`, `rl-tool`, ...) may get small refactors that pull logic away from a window, socket or process, so it
  can be tested; nothing a player notices, and `validate all` if the game binary's code path changed.
* **No coverage exclusions** (`--ignore-filename-regex`, attributes, `cfg` tricks) without asking the owner.
  Code that truly cannot run (a defensive branch the callers never reach) is listed in Result with a reason.
* **Tests that guard rules**: where a test pins one of the original's bugs (`docs/FIXES.md` C-items) or a `Fix::*`,
  name it (`c02_captain_bonus_applies_to_any_unit_nearby`) and test both profiles when a fix id switches it.
* Keep tests fast: the whole `cargo test --workspace` should stay well under a minute.

## Measuring

`tools/coverage.sh [--no-run] [PATH ...]` runs `cargo llvm-cov --workspace` (niced, `-j 12`, `timeout 1500`; JSON
and lcov under `target/coverage/`) and prints the per-file table (lines, uncovered, %, sorted by uncovered; paths
relative to `crates/`, e.g. `rl-game/src/crt`, a file or a whole directory), the total of the filtered files,
the workspace total, and the workspace figure with inline test modules dropped. `--no-run` re-filters the last
run without rerunning the tests (seconds). A full run takes under a minute with a warm build, ~10 minutes cold.

**Test code in the totals.** Separate test files (`tests.rs`, `*_tests.rs`, `tests/`) are not in llvm-cov's report at
all. Inline `#[cfg(test)] mod tests { .. }` blocks in a source file are counted, and are almost fully covered, so
they raise the percentages (2026-12-18: 61,454 lcov lines of which 11,038 are inline test code; dropping them
the workspace is 57.7% instead of 65.0%; the two sets of line counts differ a little, lcov vs JSON). The tool
prints that second figure (it takes the trailing `mod` that follows a `#[cfg(test)]` as test code). The 90% goal
is measured as llvm-cov reports it: the first figure, inline tests included, no exclusions (owner decision,
2026-12-18). The second figure is for information only.

The model test: `crates/rl-game/src/units/tables.rs`, `free_tables_releases_every_table_row_and_block` (synthetic
`FlatBackend`, named globals, a helper to build the tables, asserts on the heap). Copy its shape.

## A batch is done when

* every file in its table is at 90% or more, or Result says why not (file, lines, reason);
* `tools/ci-local.sh` is green, its test lint included (and `validate all` if non-test game code changed), and
  `python3 -I tools/test_lint.py` prints no raw-write warning for the batch's lines, or Result says why;
* Result lists: coverage before/after for the batch's files, tests added, anything that looked wrong in the port.
* `python3 -I tools/test_ledger.py` rerun after the batch's commit, and `docs/TEST_LEDGER.md` committed (which batch
  and model wrote each test).

## Batches and models

Tiers: **opus** where the expected values need reasoning about a state machine or a rule (units' walk and the two
giants, combat, AI decisions and waves, save format and tick); **sonnet** for wide but shallow code; **haiku** for
small leftover files and libc behaviour, escalating to sonnet if a file resists (say so in Result).

| batch | model | lines | uncovered | % on 2026-12-18 | after |
|---|---|---|---|---|---|
| UT-01 Coverage tool, baseline, test conventions (no files of its own; every other batch depends on it) | sonnet | | | | |
| UT-02 Units: walking and routes | opus | 1592 | 1500 | 5.8 | 99.0 |
| UT-03 Units: unit step and work step (the giants) | opus | 1210 | 1068 | 11.7 | 99.5 |
| UT-04 Units: combat and projectiles | opus | 1239 | 963 | 22.3 | 99.3 |
| UT-05 Units: lifecycle, orders, carriers, selection | sonnet | 4749 | 1772 | 62.7 | 99.1 |
| UT-06 AI: planner, economy, control | opus | 1199 | 1185 | 1.2 | 99.4 |
| UT-07 AI: waves, ghosts, save/load | opus | 1146 | 963 | 16.0 | 99.7 |
| UT-08 AI: script steps, tasks, squads | sonnet | 3289 | 1549 | 52.9 | 98.6 |
| UT-09 Buildings: per-kind step, training, traffic, construction | sonnet | 1737 | 1717 | 1.2 | 99.0 |
| UT-10 Buildings: tile sprites, placement, orders and the small ones | sonnet | 3744 | 1736 | 53.6 | 98.5 |
| UT-11 Input, screens, menu | sonnet | 1930 | 1673 | 13.3 | 99.6 |
| UT-12 Save game, research, game tick | opus | 1828 | 1361 | 25.5 | 98.7 |
| UT-13 Trade and multiplayer commands | sonnet | 2748 | 1223 | 55.5 | 97.8 |
| UT-14 Map, lists, animation, misc | sonnet | 3469 | 1600 | 53.9 | 99.0 |
| UT-15 Sound, sprites, text, video | sonnet | 3363 | 840 | 75.0 | 98.4 |
| UT-16 HUD, startup, window and the small game files | haiku | 4468 | 934 | 79.1 | 97.9 |
| UT-17 C runtime and difftest | haiku | 7786 | 960 | 87.7 | 97.2 |
| UT-18 Host side: rl-hybrid, rl-host, rl-net, rl-platform | sonnet | 10456 | 1155 | 89.0 | 96.3 |
| UT-19 Binaries and tools: rising-lands, rl-tool; already-high crates | sonnet | 6745 | 708 | 89.5 | 97.8 |
| UT-20 Close: 90% gate in ci-local, report (tops up whatever is short) | sonnet | | | | |
| **workspace** (after: 67,058 lines, 1,202 uncovered) | | 63144 | 22077 | 65.0 | 98.2 |

The already-high crates (`rl-mem`, `rl-assets`, `rl-media`, `rl-port-macros`, 93-100%) are in UT-19 only for a top-up.
Covering about three quarters of today's 22,077 uncovered lines reaches 90%; each batch aiming at 90% of its own
files gets there with a margin, UT-20 closes any gap and turns the line into a gate.
