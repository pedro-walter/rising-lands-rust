# Multiplayer plan (MP-01 .. MP-04)

Written 2026-12-11 by the main thread, from the owner's answers to D3 (`docs/P5_PLAN.md`) and a read of the code. **MP-01 .. MP-04
are done (2026-12-13)**: what was confirmed is marked below; details in the batches' Results.

## What the owner asked for (2026-12-11)

1. **Test multiplayer with two copies of the game on this machine**: one hosts, the other joins; commands given in one copy must
   show up in the other. An agent can do this alone.
2. **Optional computer clans in a network game** (off by default). Because they could drift, **only the host computes the AI** and
   sends the result to the others.
3. **Find ways to avoid desync, and to resync when it happens anyway.**

The 20 multiplayer rows are `verified` since MP-01 (two copies, ports on and off, `batches/P4-11.md` lists them). D3 is answered by
this plan: multiplayer is tested before the emulator is removed (P5-09). The order relative to P5-02 .. P5-08 is the owner's call
(recommended: MP-01 next, while the emulator is still the default and a ports-off pair can serve as the reference).

## How network play works (read from the code)

* **Every peer simulates the whole game** (lockstep). Per tick, `tick.rs` `game()` loops over clans 0..4 by controller
  (`players::controller_reg`): the local human (`LIST_OWNER`) runs `input::handle` and sends its 16-byte record
  (`multiplayer::send_record_flag`, `0x45ec9f`); a remote human's record is awaited (`commands::await_records`, `0x45ea7c`); an AI clan
  runs `ai::clan_tick_done`. Then `commands::run_command` (`0x45edc0`) applies each clan's record: 39 commands (select, build, send,
  attack, trade, ally, ...). Clan 4 (monsters) is skipped in a network game.
* **Hosting** (`multiplayer/screen.rs` `host_game`, `0x4694d4`) sets clan 0 human and clans 1-3 to *no controller*; the game start
  (`tick.rs` `start_network_game`) makes every lobby player a human clan. So the original never has AI in a network game, though
  the tick loop would run it.
* Transport: `crates/rl-net` (fix F08) replaces DirectPlay: TCP star through the host, UDP discovery on port 47624, `RL_JOIN` for
  explicit addresses, UPnP port mapping on host unless `RL_NO_UPNP` is set. `rl-host/src/dplay.rs` is the DirectPlay host service;
  a lockstep replay uses `Offline` (no sockets), which is why `mp-lobby`/`mp-game` never had a second peer.

## Drift sources found by reading (MP-01 confirms each)

1. **The AI's generator is seeded from the clock** (`ai::profile::init_defaults`, `0x47fb15`, calls `zones::rand(ctx, 0)` which
   reads `timeGetTime`). AI run on two peers would differ at once. With host-only AI (MP-03) this does not matter.
   **MP-03**: C18 sends this seed too, and the host's deltas carry its later values; only the host draws from it.
2. **The game RNG (`0x497164`) is seeded once, at start-up** (`startup::init_game` calls `rng::bump_seed(1)`), not when a network game
   starts. Anything that drew from it before (a single-player game played first, menu effects) leaves peers with different seeds.
   The seed is not in save files either (C11). Likely fix: the host sends its seed (and the AI seed) with the start message.
   **Confirmed by MP-01** (`seed` pair: a different seed before the game drifts at step 1, ports on and off).
   **Fixed by MP-02** (C18): the host's seeds go to every peer at the start; the `seed` pair is identical.
3. **Code that depends on the local player** (`LIST_OWNER`, the view, the cursor): e.g. `load_map_file` reads view positions only for
   the local clan; tile ageing has a network-game branch (`age_all_tiles` instead of `age_view_tiles`), so the original authors
   knew this class of bug. Whether any such branch reaches shared state is for MP-01 to measure. **MP-01**: none seen in `idle`
   and `cmds`; but a right click deselected on one peer only (unit lists, unit `+0xbd`), C17 (fixed in MP-04). The local memory is listed in
   `layout/multiplayer.rs` (`LOCAL_STATE`, `LOCAL_HEAP`). **P6-69**: more of it was missing from the list (false alarms, each a needless
   resync), and four things really drift: tile pictures, gates and alliance proposals (C51, `fixed`), and barter between two players (C53, `fixed`, P6-71).
   **P6-71**: so does what a player did before in the same run: the veterans of his campaign (C52) and the remains of a barter (C53), both cleared at the start under `fixed`.
4. **Clock reads** in `misc/animation.rs`, `video.rs`, `sound.rs`: check that none feeds shared state.
5. **Host floating point**: `fpatan` uses the platform's `f64::atan2` (P5-07 removes that); peers on different OSes could differ.
6. **Different versions or data**: nothing checks that both peers run the same build, rules profile and map file.
   **MP-02**: checked when a peer connects (protocol 2, F08); the `build` and `map` pairs are refused.

## Design

### MP-01: two copies, side by side

* A harness (`rl-tool mp-pair` or a script) starts two **headless** copies on loopback only (`RL_NO_UPNP=1`, `RL_JOIN=127.0.0.1`,
  separate `RL_USERDIR`s; no LAN broadcast if it can be avoided, see the batch), drives host and joiner from input scripts in the
  scenario format, and on both dumps a hash of the **shared state** per tick plus screenshots at chosen ticks. The owner uses this
  computer: no windows unless asked, low priority as usual.
* The first tick where the hashes differ, with the differing addresses, is the report. Shared vs local memory has to be classified
  (view, cursor, selection UI, sound state and `LIST_OWNER` are local); start from the whole hash and narrow it down.
* With the emulator still present, run the pair **ports on** and **ports off**: the original exe in two copies is the reference for the
  20 multiplayer rows, which can then be `verified`.
* Reproduce C15 (the host leaves mid-game: the joiner crashes at `0x46ceaa`) and fix it under its id. **Done**: the joiner in fact
  waited forever (the original switches clan 0's screen); fixed ports on, the joiner goes back to the menu.
* This is the one place where tests open sockets: an opt-in local tool, not part of `validate`, `ci-local` or GitHub CI. Loopback only;
  never UPnP.

### MP-02: detect and resync

**Done (MP-02, 2026-12-13)**: `crates/rl-hybrid/src/netsync.rs`, fixes C18 and C19, the pairs `drift`, `build`, `map`;
details in `batches/MP-02.md` Result. As designed below, except: no pause message, and the heap layout is checked, not sent.

* **Avoid**: at game start the host sends seeds (game and AI), rules profile, build id and map hash; a joiner that differs refuses with
  a message. Fix whatever MP-01 found.
* **Detect**: every N ticks each peer sends a hash of the shared state; the host compares.
* **Resync**: on a mismatch the host pauses, sends a compressed snapshot of the shared state (savegame data plus what saves miss:
  RNG seeds, AI state, heap state), the peers load it at the same tick, play continues. The same path later allows rejoining.
* Anything a player notices (a pause, a refusal) is a fix behind a `Fix::*` id in `docs/FIXES.md`; ask the owner for its default.

### MP-03: optional computer clans, run by the host

**Done (MP-03, 2026-12-13)**: fix C20, `crates/rl-hybrid/src/netsync.rs` (`ai_tick_begin`/`ai_tick_end`), the pairs `ai`,
`ai-ally`, `ai-long`; details in `batches/MP-03.md` Result. As designed below, except: the option is an F10 options row of the
host (the lobby screen is the original's), the host logs the tick's native writes instead of diffing all memory, and notices
carry what the tick tells a human on another peer. No heap change was seen in an AI tick (detected and logged if one happens).

* A lobby option (off by default; a `Fix::*`/feature id, owner-approved 2026-12-11) gives empty clans to the computer.
* **Only the host runs `ai::clan_tick`.** The AI changes game memory directly (units, buildings, lists, diplomacy, trade, the shared
  RNG), not through the 39 commands, so it cannot be sent as commands. Recommended: the host records the AI tick's **memory writes**
  (all ports write through `Ctx`) and sends them as a delta; each peer applies it where it would have run that clan's AI, exactly as it
  already waits for a human's record (`await_records`). The delta carries the RNG seeds, so peers stay in step.
* Risks: the heap allocator state must match (an AI allocation on the host only must be mirrored); the delta size per tick (measure);
  local-only memory must not be in the delta. One human against computer clans with no second peer is just a skirmish: decide with the
  owner whether the lobby allows it.

## Batches

| id | what | depends on | model |
|---|---|---|---|
| MP-01 | two-copy harness on loopback, drift report, 20 rows verified, C15 | P5-01 | opus |
| MP-02 | handshake, desync detection, resync snapshot | MP-01 | opus |
| MP-03 | optional computer clans, AI on the host, write deltas | MP-02 | opus |
| MP-04 | right-click deselect sent as command 0x3 (C17) | MP-03 | sonnet |

All three before P5-09 (D3). One at a time, each with the owner's go-ahead.
