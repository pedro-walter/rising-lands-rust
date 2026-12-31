# Batches

One file per unit of work an agent can finish in one session. Phases and order are in `docs/PLAN.md`.

## Protocol

1. Pick the lowest-numbered batch with `status: open` whose `depends on` batches are all `done`.
   Batches in the same wave without a dependency between them can run in parallel (separate worktrees).
2. Claim it: set `status: claimed` and `claimed by:`, then commit and push that change alone (where: see
   below). If the push is rejected, pull and check that nobody else claimed the batch first.
3. Do the work. Read only what the batch lists under **Read**.
4. Fill in **Result** (a few lines for the next agent) and finish as below, once fmt, clippy and tests pass.

How to publish depends on how many agents are working:

| | single agent | parallel agents (separate worktrees) |
|---|---|---|
| claim | push to `master` | push on branch `batch/<id>` |
| finish | set `status: done`, fast-forward `master` to your work (rebase first if it moved), push; no PR | set `status: review`, open a PR; the merge sets `status: done` |
| CI | `tools/ci-local.sh` green before the done push; GitHub CI not awaited | `gh pr checks --watch`, fix until green |

No force pushes. A single-agent batch counts as `done` once `tools/ci-local.sh` passes (the Linux x86_64
jobs of `ci.yml`); if it cannot be made to pass, set `blocked`. GitHub CI need not be green for every batch
(owner, 2026-12-07): it also covers Windows, macOS and ARM, and whoever finds a master run red fixes that
before marking the next batch done.

Statuses: `open`, `claimed`, `review`, `done`, `blocked` (say why in Result).

P3 batches are generated: `python3 -I tools/plan_batches.py next -n 3 --write` cuts the next ready
ones from `inventory/functions.csv`. Giant functions get hand-written `P3-G*` files.

## Index

| id | title | depends on | model |
|---|---|---|---|
| P0-01 | Workspace, CI, import rl-assets and rl-tool | | sonnet |
| P0-02 | Import rl-emu as rl-hybrid (+ rl-media, rl-net, rl-host split) | P0-01 | opus |
| P0-03 | Local RE environment (`tools/setup-re.sh`, Ghidra scripts) | P0-01 | sonnet |
| P1-01 | `rl-platform` API + headless backend | P0-02 | opus |
| P1-02 | winit + wgpu present (softbuffer fallback) | P1-01 | opus |
| P1-03 | cpal audio + mixer port | P1-01 | sonnet |
| P1-04 | Switch rl-hybrid to rl-platform, remove SDL2 | P1-02, P1-03 | opus |
| P2-01 | Spike: Watcom ABI glue and nested guest calls | P0-02 | opus |
| P2-02 | Exact inventory from Ghidra (bounds, xrefs, ABI, globals) | P0-03 | opus |
| P2-03 | `#[port]` macro, registry, `RL_NATIVE` | P2-01 | opus |
| P2-04 | `rl-mem`: Mem trait, Flat backend, `view!`, layout seed | P2-01 | opus |
| P2-05 | Capture + difftest | P2-03, P2-04 | opus |
| P2-06 | Lockstep replay, scenarios, coverage | P2-05, P1-01 | opus |
| P2-06b | Capture speed | P2-06 | opus |
| P2-06c | Capture call counts that depend on shards | P2-06b | opus |
| P2-07 | Agent tooling (`slice`, name import) + first ported function + first P3 wave | P2-02, P2-05 | opus |
| P3-*  | generated porting batches | P2-07 | sonnet (leaves), opus (AI, pathfinding, giants) |
| P3-CRT | C runtime equivalents | P2-07 | sonnet |
| P4-01 | Stub census; Win32 thunk calls in ported code to the host trait | P3 | sonnet |
| P4-02 | DirectDraw host service; `0x43ee21` | P4-01 | opus |
| P4-03 | DirectSound host service; audio hash | P4-02 | opus |
| P4-04 | DirectPlay object host service; `0x46c9d3`; X1 message injection | P4-03 | opus |
| P4-05 | Resumable native ports (yield points); `0x47c82c` | P4-01 | opus |
| P4-06 | Giant `0x429278` (G03) | P4-05 | opus |
| P4-07 | Game tick `0x42c868`, `0x42c3e4`, `0x43ed0e` | P4-05, P4-04 | opus |
| P4-AUDIT | Wrongly retired functions: the AI script's | P4-07 | opus |
| P4-07a | AI script: basics (44 functions) | P4-07 | sonnet |
| P4-07b | AI script: sites, buildings, research (51) | P4-07a | sonnet |
| P4-07c | AI script: squads (39) | P4-07a | opus |
| P4-07d | AI script: resources (34) | P4-07c | sonnet |
| P4-07e | AI script: war (23) | P4-07a, P4-07b, P4-07c | opus |
| P4-08 | Native main loop `0x460170`, `0x47500e`; host services; quit scenarios (done) | P4-06, P4-07 | opus |
| P4-09 | Native entry point; `P4-CRT` rows (done) | P4-08 | opus |
| P4-10 | `P3-CRT-cold` rows; synthetic difftest (done) | P4-01 | opus |
| P4-11 | P4 exit check; write P5 batches (done) | P4-01..P4-10, P4-07a..e | sonnet |
| P5-01 | Keep the oracle: tag, fixture archive, thin spots (done) | P4-11 | sonnet |
| P5-02 | `m01-marks` (owner decision D4) (done) | P5-01 | sonnet |
| P5-03 | Prove no guest code can run; delete guest-address patches and hooks | P5-02 | opus |
| P5-04 | Host state without `Uc` | P5-03 | opus |
| P5-05 | Flat machine, `--backend flat` | P5-03, P5-04 | opus |
| P5-06 | Frontend, debug console, audio on the flat machine | P5-05 | opus |
| P5-07 | Own `atan2` (platform-independent `fpatan`) | P5-01 | opus |
| P5-08 | `emu` feature, flat by default (done) | P5-06, P5-07 | sonnet |
| P5-09 | Remove Unicorn (done) | P5-08 | sonnet |
| P5-10 | Verify the last ported game rows (done) | P5-09 | opus |
| MP-01 | Multiplayer: two copies on loopback, drift report, 20 rows verified, C15 (`docs/MULTIPLAYER_PLAN.md`) (done) | P5-01 | opus |
| MP-02 | Multiplayer: handshake, desync detection, resync (done) | MP-01 | opus |
| MP-03 | Multiplayer: optional computer clans, AI run by the host (done) | MP-02 | opus |
| MP-04 | Multiplayer: right-click deselect sent as a command (C17) (done) | MP-03 | sonnet |
| MP-05 | Multiplayer: no movie on an alliance with no name (C16); AI seed in real games | MP-04 | sonnet |
| MP-06 | Multiplayer: the pairs `ai-ally` and `ai-long` under `fixed`, a short one under `original` (done) | P6-30, P6-48 | opus |
| P6-01 | Replay coverage of the giants' unreached code (done) | P5-10 | sonnet |
| P6-02 | Rule fixes of the computer clans (C22 to C25), `RL_RULES` (done) | P5-10, UT-06 | opus |
| P6-03 | The remaining suspected bugs of the original, `fixed` profile (done) | P6-02, UT-12 | opus |
| P6-04 | The store bugs C37 and C38, `fixed` profile (done) | P6-03 | opus |
| P6-05 | C34: the sound of a building that is left, made audible (done) | P6-14 | opus |
| P6-06 | C40: only living monsters hold the waves back (done) | P6-14 | opus |
| P6-10 | Freeze today's build and the baselines (done) (`docs/P6_PLAN.md`) | P6-04, UT-20 | sonnet |
| P6-11 | Committed audio hashes (done) | P6-10 | sonnet |
| P6-12 | Hashes of pixels and of save files (done) | P6-10 | sonnet |
| P6-13 | Digest per subsystem (done) | P6-10 | opus |
| P6-14 | Replays under `fixed`; the missions no scenario plays (done) | P6-10 | sonnet |
| P6-18 | Which scenarios reach which function (done) | P6-10 | sonnet |
| P6-15 | The bridge, proven on the random seed (done) | P6-13 | opus |
| P6-16 | Fixtures through the bridge; ledger of retired ones (done) | P6-15 | opus |
| P6-30 | Projectiles leave the original's memory (first slice of part C) (done) | P6-16 | opus |
| P6-40 | Options rows for the new features, the rules profile and C40 (done) | P6-05, P6-06 | sonnet |
| P6-42 | Control groups: double press centres the view (done) | P6-14 | sonnet |
| P6-43 | Research progress shown during a mission (done) | P6-14 | sonnet |
| P6-44 | Campaigns: folders, checkpoints, autosave (`docs/CAMPAIGN_PLAN.md`; P6-51 and P6-52 follow) (done) | P6-40 | opus |
| P6-45 | Mod folder: loose files (done) | P6-14 | opus |
| P6-47 | Skirmish trial (done) | P6-14 | opus |
| P6-53 | Study: changing the rules midway (`docs/CAMPAIGN_PLAN.md`) (done) | P6-06 | opus |
| P6-54 | C41: a clan's script that never ends (done) | P6-47 | opus |
| P6-55 | Findings of the owner's playtest: C42 thousand marks that stay, C43 picture of an overfull store, discovery texts (done) | P6-54 | opus |
| P6-56 | Pace of the monster waves; unearned experience (C44) (done) | P6-55 | opus |
| P6-57 | Review of unit names and English words in the texts (done) | | sonnet |
| P6-58 | A second endless script (farm work), and a general guard; stores after a load (C45 to C47) (done) | P6-54 | opus |
| P6-59 | A change of rules in a campaign under way (done) | P6-44, P6-53 | opus |
| P6-51 | The campaign screens: new, continue, list, delete (done; texts and F10's label may still change) | P6-59 | opus |
| P6-52 | Mission select: a passed mission played again starts a new campaign (done) | P6-51 | opus |
| P6-20 | Named fields for the units (done) | P6-58, P6-30 | opus |
| P6-21 | Named fields for the buildings (done) | P6-20 | opus |
| P6-31 | The economy (stocks, storage) leaves the original's memory (done) | P6-21, P6-30 | opus |
| P6-36 | Players and diplomacy leave the original's memory (done) | P6-31 | opus |
| P6-22 | Named fields for the computer clans, table of script steps (done) | P6-21 | opus |
| P6-60 | Study before the units move: cost of the difftest, unchecked tables (done) | P6-36 | opus |
| P6-61 | Preparation for the buildings: cheaper difftest, tables behind a pointer (done) | P6-60, P6-22 | opus |
| P6-62 | Preparation for the buildings: addresses out of the ports (done) | P6-61 | opus |
| P6-63 | The buildings leave the original's memory; then the owner decides about the units (done) | P6-62 | opus |
| P6-64 | Mission 9 keeps its map when restarted after a load (done) | P6-52 | opus |
| P6-48 | Skirmish against computer clans on the network maps ("jogo personalizado"): done | P6-54, P6-52 | opus |
| P6-65 | Researches that do nothing or do harm: make them work, `fixed` only (done) | | opus |
| P6-66 | Our menus and notices in the game's own look (look A in the menus, C during a mission; done) | | opus |
| P6-68 | The druid's blow, the nova's target, the map of missions 10, 12, 17 (owner's picks; done) | P6-65, P6-64 | main |
| P6-46 | Replay files for players: the engine and the screens (done) | P6-48, P6-66 | opus |
| P6-50 | Network games through a relay server: a code instead of an open port (done) | | opus |
| P6-69 | Do spells and new units make a network game drift? (done; C51) | | opus |
| P6-71 | Barter between two players in a network game (done; C53) | P6-69 | opus |
| P6-72 | Custom games inherit the veterans of a campaign (C52) (done) | P6-56 | opus |
| P6-73 | The relay on Windows and macOS: CI green again (done) | P6-50 | opus |
| P6-41 | Room for our own data behind a saved game (done) | P6-63 | opus |
| P6-49 | Rally points, then production queues (study done and answered; part A is P6-77) | P6-41, P6-63 | opus |
| P6-74 | Autosave in custom games (done) | P6-48, P6-44 | opus |
| P6-75 | Preparation for the units: addresses out of the ports (done) | P6-63 | opus |
| P6-76 | The units leave the original's memory (done) | P6-75 | opus |
| P6-77 | Rally points without a look, part A of P6-49 (done; C54) | P6-71 | opus |
| P6-78 | Commands sent ahead in network games (done; C55) | P6-71 | opus |
| P6-79 | Barter between two players: both open, both agree, clear endings (done; C53) | P6-71 | opus |
| P6-80 | Rally points: the owner's answers (done; C54) | P6-77 | opus |
| P6-85 | Rally points on the screen, part B of P6-49 (done; C54) | P6-80 | opus |
| P6-86 | Production queues without a look, part C of P6-49 (done; C56) | P6-77, P6-80 | opus |
| P6-87 | Production queues on the screen (C56, part D of P6-49) (done; C56) | P6-85, P6-86 | opus |
| P6-88 | Faults of network games seen in P6-78 and P6-84 (review; C57) | P6-78, P6-84 | opus |
| P6-70 | Recordings that can be shared, and played by any version (open; plan reviewed, waits for the owner's start) | P6-46 | opus |
| P6-81 | A free view while watching a recording (open; waits for the owner's start) | P6-70 | opus |
| P6-82 | Recordings of network games (open; waits for the owner's start) | P6-70, P6-78 | opus |
| P6-83 | Where the other players were looking (open; later, if it makes sense) | P6-82 | opus |
| P6-84 | Chat between the players of a network game (done) | P6-71, P6-50 | opus |
| P6-67 | The port, its owner and Claude in the credits (done) | P6-66 | sonnet |
| UT-01 | Coverage tool, baseline, test conventions | P6-01 | sonnet |
| UT-02 | Units: walking and routes | UT-01 | opus |
| UT-03 | Units: unit step and work step (the giants) | UT-01 | opus |
| UT-04 | Units: combat and projectiles | UT-01 | opus |
| UT-05 | Units: lifecycle, orders, carriers, selection | UT-01 | sonnet |
| UT-06 | AI: planner, economy, control | UT-01 | opus |
| UT-07 | AI: waves, ghosts, save/load | UT-01 | opus |
| UT-08 | AI: script steps, tasks, squads | UT-01 | sonnet |
| UT-09 | Buildings: per-kind step, training, traffic, construction | UT-01 | sonnet |
| UT-10 | Buildings: tile sprites, placement, orders and the small ones | UT-01 | sonnet |
| UT-11 | Input, screens, menu | UT-01 | sonnet |
| UT-12 | Save game, research, game tick | UT-01 | opus |
| UT-13 | Trade and multiplayer commands | UT-01 | sonnet |
| UT-14 | Map, lists, animation, misc | UT-01 | sonnet |
| UT-15 | Sound, sprites, text, video | UT-01 | sonnet |
| UT-16 | HUD, startup, window and the small game files | UT-01 | haiku |
| UT-17 | C runtime and difftest | UT-01 | haiku |
| UT-18 | Host side: rl-hybrid, rl-host, rl-net, rl-platform | UT-01 | sonnet |
| UT-19 | Binaries and tools: rising-lands, rl-tool; already-high crates | UT-01 | sonnet |
| UT-20 | Close: 90% gate in ci-local, report | UT-01..UT-19 | sonnet |
