# Where we left off (handoff)

Cold-start page: state, how to work, what comes next. Keep it short; details are in the batch files' Results and
the git log. Last updated 2027-01-01.

## Now (2027-01-01): start here

* **Work moved from the laptop to the desktop (2027-01-01).** Desktop: toolchain and game files checked, `tools/ci-local.sh` passed at 7e227a4 (3090 tests, 0 failed). The laptop's untracked `local/` data and the job queue's history (database and logs, up to job 2482) are copied over; files replaced by newer ones are in `local/replaced-2027-01-01/`, the desktop's older queue database in `local/queue/before-2027-01-01/`. Google Cloud SDK is in `~/google-cloud-sdk`; the queue's cloud is off in this computer's `queue.toml`.
* `validate all` on the laptop alone (2027-01-01, 7e227a4, job 2484): 192 of 192 in 934 s, 4345 task-seconds, 6 slots; the owner read 45 W total at the wall. Its system Python (3.10) cannot run the queue: put `~/.pyenv/versions/3.11.3/bin` first in `PATH`. The desktop has not run `validate all` since the move.

* P6-72 (C52, custom games without the veterans of a campaign) is merged (2026-12-28).
* P6-73 is merged (2026-12-29): GitHub CI, red since P6-50, is green on Windows and macOS. The relay kept a stuck pair for 30 s on Windows. Open: `Net::close` in `rl-net` may do the same there (`batches/P6-73.md`).
* P6-69 (C51) and P6-71 (C53: barter between two players, in step on every machine) are merged (2026-12-29); C52 clears the veterans of a network game too (they did make it drift). The owner's answers about barter are in `batches/P6-79.md`.
* `rl-tool mp-pair`: `ai-long` and `ai-places` need `--timeout 3600` on a busy machine.
* **Work goes on, several agents at once (owner, 2026-12-30, night).** For cloud checks put `~/google-cloud-sdk/bin` first in `PATH`. Budget R$25 (`tools/rlq.sh budget`).
  1. P6-79 (barter between two players: any price, a bar of what each wins or loses, no clock once both are there) and P6-80 (rally points) are merged (2026-12-30); on the merge, 427668e: `ci` (job 1094), `validate all` 192 of 192 (1095), all 34 network pairs (1096 to 1129), in the cloud.
  2. P6-78 (commands sent ahead, C55) and P6-84 (chat, key T) are merged with P6-85 and P6-86 (2026-12-31); on the merge, a207a0b: `ci` (job 2161), `validate all` 192 of 192 (2162), all 45 network pairs (2163 to 2207), ten more with the new screens and queues at 50 ms and over the relay at 150 ms (2208 to 2217). The merge had one fault of its own, fixed with a test: a late order 0x11 went to the queue (C56) before `stale.rs` looked at it.
  3. P6-88 (faults of network games seen in these batches) is merged (2026-12-31): how one player looks at the game (F11, menu, keys, a list's scroll position) is no longer compared or repaired; C57, an order does not go to a unit or building made after the click; an error line of the campaign screens. `ci` (job 2398), `validate all` 192 of 192 (2399), all 49 pairs (2400 to 2448, 2477 to 2482). Left: the menu opened from 640x480 has a mostly black background, not looked into.
  4. P6-85 (rally points on the screen: flag button, R, dots and flag) is merged (2026-12-31): `ci`, `validate all` 192 of 192, 35 pairs (jobs 1588 to 1624). Questions for the owner in its batch file. P6-86 (production queues, the rules, C56) is merged too (2026-12-31): `ci`, `validate all` 192 of 192, 37 pairs (jobs 2079 to 2117), questions in its batch file. P6-87 (their look: a row above the panel, counts, repeat button) is merged as well (2026-12-31): `ci` (job 2327), `validate all` 192 of 192 (2328), all 46 pairs and two with delay (2329 to 2376), questions in its batch file.
  5. Recordings: P6-70, then P6-81, P6-82, P6-83. Reviewed by the owner (2026-12-30), who said not to start yet.
  Where the relay runs is for the far future (owner, 2026-12-30): do not ask again.
* A network pair in the cloud: `tools/rlq.sh run bin --where cloud --cpu 2 --mem 3 --timeout 3700 -e RL_NO_UPNP=1 -e RL_BRIDGE_CHECK=1 --detach -- {bin}/rl-tool mp-pair --timeout 3600 --scenarios {scen}/mp-pair --work {work} NAME`.
* Branches and worktrees were cleaned up on 2027-01-01: only `master` is left, here and on GitHub. The 22 local branches that `master` did not contain (early batches, benchmark outputs) are in `local/unmerged-branches-2027-01-01.bundle`; all tips in `local/branches-before-cleanup-2027-01-01.txt`.
* `local/full-checks.sh <worktree> <tag>` runs `ci`, `validate all` and all network pairs on a worktree, 40 to 90 minutes; logs in `local/full-checks/<tag>/`. Written for the laptop: its log path and game folder are the laptop's, change both before using it here.
* Merged on 2026-12-29 besides those above: P6-74 (autosave in custom games), P6-75 and P6-76 (the units are owned structs), P6-77 (C54, rally points without a look; console `rally`). On the last merge, dc00a15: `ci`, `validate all` 192 of 192, all 31 network pairs. **Not played by hand yet**: a campaign with the units moved.
* The game files are not at the same place on every computer: `[game]` in `~/.config/rising-lands/queue.toml` says where; the queue uses it when `RL_INSTALL` and `RL_DISC` are not set.

On master today: P6-55, 56 (playtest fixes, calmer waves), 45 (mods), 58 (second freeze, guard, stores after a load), 53 (study), 44 (campaign folders, autosave), 16 (fixtures through the bridge),
48 (skirmish engine, no menu: `--skirmish CRANE --rivals 1 --level normal`).

1. **P6-30 (projectiles), P6-59 (a change of rules counts from the next load or mission) and MP-06 (the pairs `ai-ally`, `ai-long` under `fixed`) are merged (2026-12-24).** Owner, same day: the screenshots of P6-59 are fine, the row stays
   `REGRAS DO JOGO` for now (P6-51 looks at the label again). **Part C goes on in small slices** (order in `batches/P6-30.md`: P6-20, P6-21, then P6-31), and is decided again before the units (P6-33).
2. P6-20 and P6-21 (named unit and building fields, check `tools/unit_offsets.py`) and P6-51 (campaign screens) are merged (2026-12-24). Owner, same day: the screenshots of P6-51 are fine, the texts were not looked at closely (they went in as proposed, table in `batches/P6-51.md`), F10 keeps `REGRAS DO JOGO`; a skirmish without a campaign may save in the automatic campaign's slots until P6-48. P6-31 (economy as owned structs) is merged too: 192 of 192, all 20 pairs under check, CPU 0.3 to 1.9% higher in the median (within the noise, but every time). P6-36 (players and diplomacy) is merged too (2026-12-25): no CPU cost to be seen (a build alone can shift times by 5 to 7%, so P6-31's figure says little), the full difftest takes about 14% more. P6-22 (named fields for the computer clans, script steps as a table) is merged (2026-12-25). **Owner, 2026-12-25, after the study P6-60: prepare (P6-61, P6-62, both merged), then the buildings (P6-63, merged 2026-12-26, no cost to be seen; its Result has the part for the decision about the units); decide again before the units.** A new save format (P6-35) must still load old saves (`docs/P6_PLAN.md`). P6-52 (a passed mission played again) is merged (2026-12-25; the owner may fine tune the texts later); P6-64 (mission 9 keeps its map after a load and restart) and the menu half of P6-48 are merged. Not tried yet for P6-51: a real window, Windows and macOS, going on to the next mission in a campaign made there.
3. Owner, 2026-12-25: P6-46, P6-49 and P6-50 have the go-ahead, in any order; travelling for about ten days, will not playtest and will "nitpick later". **P6-57 is taken up**: the owner sent the reviewed texts back the same evening: `local/text-review/texts.reviewed.json`, the changes in `diff.txt` beside it. They are in, but only in a player's run (`Vfs::own_texts`): the names are in the game's memory, which recordings and replays compare. Two new batches: P6-65 (researches that do nothing: make them work under `fixed`) and P6-66 (our menus in the game's own look), both decided the same day. P6-57, P6-64 (mission 9), P6-65 (C48) and P6-68 (C49, C50) are merged (2026-12-25). P6-66 (our menus in the look of the game, `look.rs`) is merged too. P6-62 is merged (2026-12-26). P6-63 (buildings) is merged too: the owner said yes to the units (2026-12-26). P6-46 (replay files, GRAVAÇÕES, recording on by default) and P6-50 (relay server `crates/rl-relay`, off without `relay=` in `options.txt`; nothing goes online without the owner; **delay slows any network game**: half speed at 20 ms each way, table in `batches/P6-50.md`) are merged (2026-12-26); both have questions for the owner. P6-41 (room for our data behind a save, `State::extra`) is merged. The study of P6-49 (rally points, queues) is done and answered (targets; the queue's repeat is off at first), so it can be built after the pause. P6-70 (shareable recordings) is for later: **remind the owner to review its plan before anyone starts it**. After the pause, by the owner's answers of 2026-12-26: the units (preparation first), commands sent ahead in network games (`batches/P6-50.md`), rally points part A, autosave in custom games (`batches/P6-48.md`). **Paused by the owner (2026-12-26): nothing new starts before they say so**; P6-69 (network drift) is finished on `batch/P6-69` (`a348244`, `ci` 686 and `validate all` 687 pass) and **not yet reviewed or merged: the review is the first thing after the pause** (merge master into it, build P6-71 on it, check both). The owner wants barter between two players repaired together with it: `batches/P6-71.md`, built on `batch/P6-69`; both go to master together. P6-48 (JOGO PERSONALIZADO) and P6-67 (credits) are merged (2026-12-26). P6-61 is merged; the study's prototype, repaired, is `local/p6-61/` (for P6-63).

Pace (owner, 2026-12-23): **two agents at once** at most, each in its own worktree, reviewed and merged by the main session; the queue's cloud stays **off**. This replaces "one batch at a time" below.
The veterans list stays in both profiles. Texts and screenshots of anything a player sees go to the owner; while they travel (to about 2027-01-04) clean work is merged and they nitpick later, but rules and balance still wait for their answer.
Playtest of the owner, 2026-12-23, build `p6-58`: the pace of the late waves is fine (in set 3, line 5, the first wave after the load was harsh, the rest fine); the store and the marks are right (C42, C43); set 2, spawn points, passes;
the sample mod works in a real window (its own title picture and mission 1 text). Being played now: a skirmish, and the owner's own game (control groups, research percentage, maximized window).

**On another computer**: `local/` (fixtures, oracle archive, playtest builds and saves, queue) and `~/.config/rising-lands/` are not in git. With the game files and `docs/HOWTO.md` the game, `ci` and the replays work;
the difftest needs `local/fixtures` copied over. `tools/run-game.sh` starts the game with the settings of `~/.config/rising-lands/env`.

## PIN: oracle archive

**`local/oracle-archive/` (P5-01, fixtures archive, gitignored): keep it indefinitely (owner, 2026-12-13 and again after P5-09). Delete it only if it becomes fully obsolete and the owner says so. No reminders.**

## Owner decisions of 2026-12-11

D1 = keep the emulator behind the `emu` feature (off by default) until P6 moves the first subsystem, then delete (the owner asked for P5-09 on 2026-12-14, before P6); D4 = port the two
functions `m01-marks` calls (P5-02 unblocked); D6 = archive in `local/oracle-archive/`; D2, D5, D7 as recommended.
D3 answered the same day: multiplayer is tested before the emulator goes, by two copies of the game on this machine; plus optional computer
clans run by the host only, and desync avoidance/resync. Plan and findings: `docs/MULTIPLAYER_PLAN.md`; batches MP-01, MP-02, MP-03.

## State

* Phase P4 (host cut-over, `docs/P4_PLAN.md`) is done: P3, P4-01 to P4-11. P4's exit check (P4-11): 0 import stubs reached; guest code in 1
  of 48 scenarios only. P5-01 (keep the oracle) is done: tag `emu-pre-p5`, `docs/ORACLE.md`, `tools/oracle-archive.sh`, archive verified. Owner decisions of 2026-12-13: C18 and C19 stay on (resync, no message); the refusal toast and C20's texts are confirmed; C20 stays off by
  default and the lobby keeps needing two humans (a single-player skirmish against computer clans is a P6 feature); C16: no movie on an alliance, done in MP-05.
  MP-01 (two copies on loopback, `rl-tool mp-pair`), MP-02 (handshake, desync check, resync) and MP-03 (optional computer
  clans run by the host, C20) and MP-04 (C17, right click sends command 0x3) are done. P5-02 is done (`m01-marks` runs no guest code: the two console routines are `hud::panels` ports). P5-03 is done: `RL_NO_GUEST=1` makes any guest instruction fatal, a test checks every literal call target is a port, the guest-byte patches and hooks are gone; F05 and F06 were missing from their ports and went in (owner to confirm, `batches/P5-03.md`). P5-04 is done: `rl-hybrid/src/core.rs` `Core` (host state and all guest memory, no `Uc`); pump, clock, lockstep, hashes, input, netsync take `&mut Core` (`batches/P5-04.md`). P5-05 is done: `rl-hybrid/src/flat.rs` `FlatMachine`, `--backend flat` in `rising-lands` and `rl-tool` (48/48 replays, audio identical, 2.2x faster; D2: only the 36-byte digit table at `0x48c31c` is read from BEGTEXT; `batches/P5-05.md`). P5-06 is done (frontend, console and audio on the flat machine; flat validate, audio and ci-local green; `batches/P5-06.md`). The owner's window check of `rising-lands --backend flat` (2026-12-13) passed. Open: the window's maximized state is not kept between runs (not handled yet; owner: fix later). The rest of the checklist (menus, sound, F10/F11, save/load, quit, debug console) also passed. P5-07 is done: `fpatan` uses an own correctly rounded `atan2` (`rl_mem::x87::atan2`); glibc differs by one ulp on rare operands, accepted by the owner as C21 (`docs/FIXES.md`); validate all passed. P5-08 is done: the flat machine is the default and the emulator is behind the `emu` feature, off by default (`batches/P5-08.md`; the owner's window check of the default build passed on 2026-12-18). P5-09 is done: the emulator, the `emu` feature, `vendor/` and the emulator-only tools are removed; the
  last state with them is the tag `emu-final` (`batches/P5-09.md`). P5-10 is done: the last unverified game rows verified by `m01-movie-mode`, recorded by the original in an `emu-final` checkout (`batches/P5-10.md`). **P5 is finished; P6 is under way (`docs/P6_PLAN.md`).**
  The owner did P4-08's window check on 2026-12-11: all checks pass.
* There is no guest code: a call of an address that is no port stops the game. The whole run is one coroutine, from the entry point (`crt::startup::entry`).
  The cold C runtime is ported too (P4-10): no `todo` row is left.
* The guest's exit ends a frame, so a scenario that quits (`menu-quit`, `m01-quit`) compares what the shutdown left.
* `inventory/functions.csv` (`python3 -I tools/plan_batches.py status`): game region 1292 verified, 6 ported (the Korean and Japanese glyphs), 565 retired, 1 n/a; crt region 162 verified,
  109 retired. No row is `todo`.
* P6-40 is done (owner approved the texts): the first launch asks for the rules, F10 has two pages, `RL_RULES` wins over the saved choice. For P6-44: set
  `options::SHOW_AUTOSAVE`, read `Prefs::autosave` (minutes, 0 is off); `Core::set_rules` only before the game runs; when a change midway may take effect: `batches/P6-53.md` (waits for the owner). Order of what comes next: `docs/P6_PLAN.md`.
* 85 scenarios (57 before P6-14). `rl-tool validate all`: all replays identical, **0 difftest failures expected** (times below). `rl-tool audio-hash all` identical.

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
* What checks a change (`docs/ORACLE.md`): `rl-tool validate all`, the difftest of the fixtures in `local/fixtures` (1151
  function directories) and every replay twice against the committed hashes; `validate --ports A,B` while iterating
  (difftest of those ports, one replay of each scenario). `rl-tool audio-hash all` after touching sound or shutdown.
* The original no longer runs in this tree: no new fixtures or recordings of it. `rl-tool record NAME` records what the
  ports do and refuses to write over a committed `.rec`/`.hashes`.
* A function no scenario reaches: a short scenario that pokes what it needs and runs `call <addr> ..` from the debug
  console (`scenarios/m05-script-*.script`, `docs/re/DEBUG.md`).

## Next work, in order

**The unit tests are done (2026-12-22): workspace line coverage 98.2%** (goal: over 90%, baseline 62.3%), UT-01 to UT-20; conventions and figures
in `docs/UNIT_TESTS.md`. `tools/ci-local.sh --coverage` fails under 90%. `validate all` and CI were green on the merged tree.
UT-18 and UT-19 reorganised the window and start-up code without changing it: **open for the owner, a look at the game in a real window.**
The synthetic maps `units/test_world.rs` (`battlefield` for
fights) and `ai/test_world.rs` (`ai_world`, a computer player on it) `tick/screen_tests.rs` (`Stage`, a tick of any screen) and
`buildings/test_world.rs` (`town`, buildings on the AI's map) are there for the other batches.

P5 is done (P5-01 .. P5-09). P6 (`docs/PLAN.md`): the idiomatic refactor, opt-in rule fixes, features: draft plan in `docs/P6_PLAN.md`.
The owner's window check of the default build (P5-08) passed (2026-12-18, a full playthrough to mission 10 with the new code, no issues); it also covers P5-09's game binary.

**P6-02 is done (2026-12-22)**, asked for by the owner ahead of the rest of P6: the first rule fixes, C22 to C25 (computer clans:
research draw, waiting lines, unit to train, order of targets), on with `RL_RULES=fixed` only; the default is `original`.
The owner is to playtest them.

**P6-03 is done (2026-12-22)**: the other suspected bugs of the original, C26 to C36 and C39, and more of C22 and C23, on with `RL_RULES=fixed` only
(owner: fix all but what P6 rewrites anyway). `docs/FIXES.md` has a list "Waiting for P6": **planning P6 has to pick it up**.
The owner playtests P6-02 to P6-04 meanwhile (`local/playtest/rising-lands`, with P6-04 since the evening of 2026-12-22, started with
`RL_RULES=fixed`); nobody has played them yet.

**Playtest saves**: `local/playtest/play-saves.sh SET [fixed|original]`, 18 saves in three sets, what to do and what to expect in `local/playtest/saves/README.md` (local only; made by the scripts in `saves/make/`). P6-05 and P6-06 are done, `fixed` only: C34 is heard in normal play, and C40 counts only living monsters towards the wave limit (missions 22 and 24 send about a quarter more waves in 55 minutes; its own switch comes with P6-40). The owner's playtest build with both is `local/playtest/rising-lands-p6-43` (`rising-lands-p6-06` is the one before P6-42). The "CACHE BLOC TRAME" picture in line 1 of set 3 comes from units the console made without a direction (`batches/P6-55.md`), not from the game. P6-56: from a full count on the waves keep 2 to 3 minutes apart (C40), and C44; build `rising-lands-p6-56`. **Open for the owner**: the veterans list (`batches/P6-56.md`), the recording `m24-waves-fixed`.

P6-47 is done, a trial: on the five network maps the computer clans do nothing because the maps hold no building sites, no waiting places and too small a stock; given those, they play on all five. The skirmish (P6-48) is recommended and waits for the owner's answers. The freeze when a barracks falls during training is fixed under `fixed` (C41, P6-54). **Open bug of the original**: a farm squad without a field makes the script go round for ever (node 326; `batches/P6-54.md`).

P6-15 is done: the bridge (`docs/BRIDGE.md`). The random seed lives in a Rust struct, written back to its old address whenever a check, the console or the network looks. `RL_BRIDGE_CHECK=1` stops a run at any use of a moved field's old place; the second run of `validate` and `replay --twice` sets it, `validate --reach` (one run) does not, so a slice of part C needs the full `validate`. Verdict: part C goes on, with changes (`docs/P6_PLAN.md`, "After the bridge").

P6-42 and P6-43 are done: a group's digit pressed twice centres the view, and the selected laboratory's panel shows the research percentage (F27, F28). Such features of a player's run hang on `Core::player_features`: on in a window, off in recordings, replays and headless runs (`RL_PLAYER_FEATURES=1|0` overrides).

P6-45 is done: mods, folders of loose files in `mods` in the user directory (F29, `docs/MODS.md`). Recordings and replays ignore them.

**P6-04 is done (2026-12-22)**: C37 (a store given up leaves its own clan's goods) and C38 (a delivery to an overfull store leaves the
stock alone), on with `RL_RULES=fixed` only. Confirmed, not fixed, for the owner: dead monsters stay in `MONSTER_ORDER_TOTAL` and stop
the waves of a long game (mission 22 after about 24 minutes, mission 24 after about 42; a fix makes late missions harder);
`feed_group_units` skips one unit for one turn (2.5 s) when another leaves healed.

**P6's plan is `docs/P6_PLAN.md`: waves 1 to 3 (P6-10 to P6-15, P6-18, P6-40, 42 to 45, 47) are approved (owner, 2026-12-22), batch files written; the rest waits.**
P6-10 is done: tag `p6-base`, frozen binaries in `local/oracle-archive/p6-base/`, `scenarios/BASELINES` and its guard `tools/baselines.py` (`docs/ORACLE.md`).
P6-11 is done: `replay`, `validate` and the queue also compare the sound with `scenarios/*.audio` (48 of 57 from the original's code); `rl-tool record` writes all a new scenario needs.
P6-12 is done: `.pixels` (the picture without addresses) and `.saves` (written save files) are compared as well; saves of the original format hold no heap addresses (`docs/ORACLE.md`).
P6-13 is done: `rl-tool digest NAME` names the subsystem, field and record where a build leaves its `.hashes`. The table (`rl-game/src/digest/table.rs`) shows two groups with no owner in part C of the plan that the game's rules depend on: the session values (tick, step counter, ..) and the clans' command records (`0x4e2458`).
P6-14 is done: a recording carries its rules profile (`rules fixed`), six `fixed` scenarios and a 1000-tick run of each mission no scenario played; `fixed` baselines show "unchanged" only. No replay reaches C31, C32 and C39.
P6-18 is done: while iterating, `rl-tool validate --reach changed` runs only the scenarios that reach what changed (`docs/REACH.md`; refresh with `tools/reach.py build`). The full `validate` stays the gate.
Until 2026-12-23 13:00 batches run in parallel, on branches in worktrees (owner); after that one at a time again.
The queue's cloud is off on the owner's word.

## Other open items

* Suspected bugs of the original found by the UT batches, not decided by the owner, both about sound: `damage::hit` plays the hit and
  destroyed sounds on the channel of building 1, whatever building was hit (`0x41a368`, `0x41a497`); `move_to_free` (`0x48b1e9`) gives the
  top channel's record the number of the channel it freed (`batches/UT-10.md`, `batches/UT-15.md`).
* Game rows still `ported`: the six Korean and Japanese glyph rows, no such font in the PT-BR release; the owner accepted them as
  unit-tested (2026-12-18, `batches/P5-10.md`).
* Giants' code no replay reaches (P6-01 cut it from about 55% to 24% of `0x44bc74` and from 34% to 23% of `0x45442c`):
  what is left needs real map situations (`batches/P6-01.md`), and `0x407dd3`'s marker tiles (replays hash the picture, but none shows them).
  P6-01's fuzz divergence (`gen_step.py 140 0x7004 4`) is explained: an attack (state 1/0x18) poked with no target mode
  makes the reach test `0x446cb5` read a goal word the original never set (stack garbage); the generator now gives
  those a mode, and the guarded `m01-step4` is recorded (`batches/P6-01.md`).
* Speed: `docs/VALIDATION_SPEED.md`, "Next".
* Windows, unchecked (owner will check it personally; no reminders): that the 512 MB guest heap (`alloc_zeroed`, `core::HostRam`; since P5-04 also the stack and the 19 MB F03 tail) is not committed and zeroed up front.
* `fpatan` uses the own `atan2` since P5-07 (C21).
* `inventory/functions.csv`: 177 rows had an unquoted comma in their notes (fixed 2026-12-11, P4-11); keep notes quoted
  (`python3 -I tools/plan_batches.py status` and a `csv.DictWriter` round trip give the same bytes). Check with `csv.reader`: every row has 23 fields.
* CI cannot replay (no game data); macOS jobs sometimes never get a runner.
* F04's queue cap relax (16 -> 50) waits on wave units leaving the guest records (`docs/FIXES.md`).
