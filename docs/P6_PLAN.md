# Phase 6 plan: owned Rust state, fixes, features

Status: **waves 1 to 4 and the projectiles slice approved by the owner, 2026-12-22**; the rest of part C is decided after that slice. It rests on three read-only surveys of the code at `7a6c719`;
nothing was prototyped, so sizes, costs and the bridge design are estimates until `P6-10` to `P6-15` prove them.
Done before this plan, at the owner's request: P6-01 to P6-04.

## What P6 is

The game is Rust, but its state still lies in a byte array at the original's addresses. P6 moves it, one subsystem at a time, into
ordinary structs with ordinary function signatures, while the `original` rules stay bit-identical. Features and `fixed` rules
go on beside it where they do not touch the same files.

## The main problem: the checks look at addresses

* The state hash covers the original data sections and every live heap block, addresses and lengths included.
* The 57 recordings hold about 28,000 `poke` and 4,000 `call` commands at raw addresses.
* The fixtures compare raw memory and registers.

So the first moved subsystem would break all three. `docs/P5_PLAN.md` expected to lose the state hashes at that point and go on with
screen and audio only. That is not necessary:

**The bridge.** An owned struct can write itself back to its original addresses (`export`) and read itself from them (`import`).
The original memory blocks stay allocated, in the same order, as a shadow. Export runs before a hash, dump, save, resync or
console command; import after a poke, a console call or a load. The committed `.hashes` then stay valid. In normal play only
saves and multiplayer pay for it.

Known weak spot: a field that `export` forgets leaves the old value in the shadow, which passes if the scenarios never change it.
A check mode fills moved fields in the shadow with a pattern after `import`, so that a forgotten field shows.

## Rules for every slice

1. Before: list the slice's globals, fields, heap blocks, functions and outside users; all checks pass on the parent commit; break one field by hand and see a check fail.
2. After: committed `.hashes` identical through the bridge; subsystem digests, audio, pixels and saves identical; fixtures pass through an adapter, or are retired with a line in a ledger (reason, unit test that replaces them); the pattern check passes.
3. An existing `.rec` or `.hashes` is never recorded again. New baselines come from the frozen build of `P6-10`, are labelled "recorded from the ports", and are fixed once a slice that uses them has started. CI rejects a changed baseline file.
4. One owner at a time for each `layout/` file, `savegame.rs`, `savefile.rs` and `netsync.rs`.
5. One full `validate` per merge, not per commit.

## Order (2026-12-22)

| wave | batches | notes |
|---|---|---|
| 1 | P6-10 | alone; everything else depends on it |
| 2 | P6-11, P6-12, P6-13, P6-14, then P6-18 | parallel; checks only |
| 3 | P6-15, and the features the owner picks | the bridge decides whether part C works |
| 4 | P6-16, P6-17; P6-20 to P6-24; P6-25 last | part B only after the fixes from the owner's playtest are in: they touch the same files |
| 5 | P6-30 to P6-34 | batch files written once the bridge is proven |
| 6 | P6-35 | |

## After the bridge (P6-15, 2026-12-22)

The bridge works, proven on the random seed only (4 bytes); its verdict is to go on with part C, with these changes (`batches/P6-15.md`):

1. P6-20 and P6-21 are a condition for P6-33: no raw offset of a table may be left when it moves, since the compiler cannot find those.
2. After P6-16, **projectiles move alone**, before the rest of P6-30: the first state that lies in a heap block and in saves. The decision about part C is taken again after it.
3. In that slice `view!` makes the owned struct and its accessors, so that ports change little and no unnamed byte is forgotten.
4. Ports of a subsystem that no scenario reaches (86 in all) get a scenario or a unit test before it moves.
5. Slot 0xffff ("nobody") is really read for units and written for buildings, past the program's data and in no hash: the owned tables need a record for it.
6. P6-17 has to make the comparison of the AI's changes cheaper: done for all moved state it would cost about 10 ms or more a step (estimate).

## Batches

Sizes in agent sessions: S = 1, M = 2-3, L = 4 or more.

### A. Checks first (no change to the game)

| id | what | after | size |
|---|---|---|---|
| P6-10 | Freeze today's build: tag, archived binaries, list of baselines, CI guard against changed ones | UT-20, P6-04 | S |
| P6-11 | Sound: committed audio hashes, compared in `validate` and the queue. Today two runs of one build are compared only with each other. The 48 older recordings in `local/oracle-archive/p6-rescue-2026-12-22` probably come from the original: confirm | P6-10 | S |
| P6-12 | Hashes of pixels without addresses, and of written save files | P6-10 | S |
| P6-13 | Digest per subsystem, so that a difference names its subsystem | P6-10 | M |
| P6-14 | Replays under the `fixed` rules, and short runs of the missions no scenario plays (only 1, 3, 4, 5 and 22 are) | P6-10 | M |
| P6-15 | The bridge, with the pattern check, proven on the random seed | P6-13 | M |
| P6-16 | Fixtures through the bridge; ledger of retired ones | P6-15 | M |
| P6-17 | Multiplayer through the bridge: resync and host-run computer clans send raw memory, and writes to owned structs would bypass the log of the AI's changes without a warning | P6-15 | M |
| P6-18 | Which scenarios reach which function, for short checks while working | P6-10 | S |

P6-11 to P6-14 and P6-18 run in parallel.

### B. Preparation inside the old layout (behaviour unchanged; no bridge needed)

| id | what | size |
|---|---|---|
| P6-20 a-d | Units: about 1,180 raw offsets become named fields, split by file | 4 × S |
| P6-21 a-b | Buildings: the same, about 250 | 2 × S |
| P6-22 a-b | AI: the same, about 240; the script steps and squad handlers, called through addresses, become a table | 2 × S |
| P6-23 | Interface, input and misc: 73 loose globals get names and groups | M |
| P6-24 | Direct calls and plain signatures in text, sprites, video, screen | M |
| P6-25 | Delete ports nobody calls (200-400 lines). Check recordings, tests and the exe's tables first: the AI script steps look unused and are not | S |

These start in wave 4, in parallel except P6-25 (last). Batches that share a `layout/` file (P6-20 a-d: `layout/units.rs`) need one of them to name
the fields first.

### C. Moving the state

| step | what | order |
|---|---|---|
| P6-30 | Projectiles; messages and minimap; research; sound channels | after P6-16, in parallel |
| P6-31, P6-36 | Economy, then players and diplomacy | done |
| P6-32 | Objectives, campaign, map sections | in parallel with P6-31 |
| P6-33 | Map planes, lists and groups, units, buildings, trade | in this order; one state struct, since they call each other in circles |
| P6-34 | AI: economy, zones, squads, tasks, then monster waves | after P6-33 |
| P6-35 | New save and network format, if wanted; then drop the shadow memory, the C runtime, COM objects and guest heap (about 10,000 lines) | last |

C is cut into batch files only once P6-15 and P6-16 have shown that the bridge works.

### D. Waiting list of `docs/FIXES.md`

| item | when |
|---|---|
| All 16 monster orders in a save | with the save extension (P6-41), or with P6-34 |
| Monsters past 16 squads; queue cap 16 → 50 (F04) | after P6-34: the two tables overlap in memory |
| Files left open | when the C file layer goes (P6-35) |
| Slot row 0xff | with P6-23, behind a `Fix`; nothing visible |

### E. Features (each needs the owner's yes)

| id | what | when | size |
|---|---|---|---|
| P6-40 | Options rows for the features below, one for the rules profile (`RL_RULES` is the only way now), and one to switch C40 (monster waves) off by itself (owner, 2026-12-22) | now | S |
| P6-41 | Save extension: a tagged block after the original data, written only when a feature needs it. Holds orders 5-16, the random seed (C11), rally points, queues. That the original ignores it is shown by its ported loader (`batches/P6-41.md`) | in review | S-M |
| P6-42 | Control groups: double press centres the view (Shift + number does it already) | after P6-40 | S |
| P6-43 | Research progress shown | after P6-40 | S |
| P6-44, 51, 52 | Campaigns with mission select and autosave (owner's idea, `docs/CAMPAIGN_PLAN.md`) | after P6-40 | L |
| P6-45 | Mod folder for loose files in the game's own formats; PNG and WAV later | now | S-M |
| P6-46 | Replay files for players; approved (owner, 2026-12-25) | now | M |
| P6-47 | Skirmish, trial only: the five network maps and some campaign maps against computer clans. The clans built nothing in 18,000 steps on one map (MP-03), so the maps are the risk | now | S |
| P6-48 | Skirmish, the feature: recommended by the trial, on all five network maps (`batches/P6-47.md`); approved, answers in `batches/P6-48.md` | after P6-52 | M-L |
| P6-49 | Rally points, then production queues; approved (owner, 2026-12-25) | after P6-41, not beside P6-21 or P6-33 | M + L |
| P6-50 | Multiplayer through a relay server; approved (owner, 2026-12-25) | any time | L |
| P6-65 | Researches that do nothing or do harm (15 dead, 2 harmful, 2 with swapped messages): `batches/P6-65.md`; make them work, `fixed` only (owner, 2026-12-25) | now | M |
| P6-66 | Our menus and notices drawn like the game's own, with its font: `batches/P6-66.md`; owner picked 2026-12-25: text alone in the menus, carved panels during a mission | before the menu of P6-48 | M-L |
| P6-67 | Ourselves (the port, the owner, Claude, the repository) in the credits: `batches/P6-67.md`; owner, 2026-12-25 | after P6-66 | S |
| later | Higher resolution (after the interface moves); web build (after the main loop loses its coroutine) | | L each |

## Decisions for the owner

Q1, Q2 and Q3: **yes** (owner, 2026-12-22). Q4: A is approved, B comes in wave 4. Q6: **P6-40, 42, 43, 44, 45 and the trial P6-47**, so
wave 3 is approved (owner, same day). Q5 is open; Q7 is answered in the batch files. The monster-wave count is to
be fixed under `fixed` (C40, P6-06; owner, 2026-12-22).

Owner, 2026-12-22 (night): yes to C41 (P6-54), to skirmish (P6-48) and to wave 4 with the projectiles slice. **Order, one agent at a time**:
P6-40, 54, 55 and 56 (playtest findings), 45, 53, 44, 51, 52, 48; then P6-16, projectiles alone, and the owner decides about part C again; P6-17 and P6-20 to 25 once the
fixes from the owner's playtest are in. Playtest bugs go first.

Owner, 2026-12-23: the two `fixed` recordings that C40, C42 and C43 change are made again; the veterans list stays in both profiles; P6-58 is approved (second endless script,
general guard) together with the stores that look empty after a load. Later that day: two agents at once, cloud off; the skirmish is called "jogo personalizado" (answers in `batches/P6-48.md`); where the work
stands: `docs/HANDOFF.md`.

| | question | recommended |
|---|---|---|
| Q1 | Keep the original hashes valid through the bridge, rather than go on with screen and sound only | yes |
| Q2 | Accept new baselines recorded from today's ports, labelled as such, for what the original can no longer answer | yes |
| Q3 | Allow replays under `fixed`; they show "unchanged", not "as the original" | yes |
| Q4 | Start A and B | yes, once the UT batches and P6-04 are merged |
| Q5 | When may saves stop being byte-identical to the original's | not before P6-35; the extension of P6-41 only when a feature needs it |
| Q6 | Which features, in which order | P6-40, 42, 43, 44, 45 and the trial P6-47 |
| Q7 | Details per feature (texts, defaults, intervals, where things are shown) | asked in each batch before work starts |

Owner, 2026-12-24: part C goes on in small slices, as `batches/P6-30.md` recommends, and is decided again before the units (P6-33).
Owner, 2026-12-25, after the study P6-60: prepare (P6-61, P6-62), then the buildings (P6-63), and decide again before the units. This replaces the order in the row of P6-33.
Owner, 2026-12-26, after the buildings (P6-63): **the units move too** (first a batch as P6-62 with the search for tables read by a 16-bit or negative index, then the move).
Owner, 2026-12-25, for P6-35: when the save format changes, old saves must stay usable, by a converter or by loading the old format and saving only the new one, whichever is easier. Proposed: load both, write the new one (the reader of the old format exists, a converter
would need it as well). To settle there: the replays compare the bytes of written saves, so the recordings need the old writer or another check; saves are written over in the new format, so an older build cannot read them any more.

## Open points

* Part C needs an owner for the session values (tick, passes, step counter, periodic flag, timer divisor) and for the clans' command records at `0x4e2458` (P6-13).
* Writes through the "no building" index 0xffff land behind the program image and are read back: list and what a moved table needs in `batches/P6-21.md`.
* Original saves hold no heap addresses (P6-12, `docs/ORACLE.md`): the same bytes with the guest heap moved, in saves of missions 1 to 5 and 22.
* The window's maximized state seems to be saved since commit `636be60`; HANDOFF still lists it as open. Needs the owner's look.
