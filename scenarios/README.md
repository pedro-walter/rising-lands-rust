# Scenarios (lockstep replay, P2-06)

Each scenario is these files, none of which holds game data:

* `NAME.script`: launch flags (`args`), length in host ticks (`ticks`) and the scripted input in
  `rl-platform` syntax (`<tick>t:<action>`, one per line; `dbg:` lines run debug console commands).
* `NAME.rec`: the recording made from it (`RL_RECORD`): input events keyed by guest frame and step, the
  RNG seed at start, and the size and FNV hash of each file the game opened (to spot another install).
* `NAME.hashes`: one line per guest frame, `<state hash> <screen hash>` in hex (`rl_hybrid::lockstep`).
  The state hash covers `.data`/`.bss` plus the live guest heap blocks except surfaces and sound
  buffers; the screen hash the primary surface's pixels and its palette's colours, so drawing ports are
  checked too. A replay that diverges says which of the two differs.
* `NAME.audio` (P6-11): what the mixer played, one line per host tick, `<hash> <peak>` (`RL_AUDIO_HASH`).
  `replay`, `validate` and the queue compare it; a scenario without one fails. It is separate from `.hashes`:
  the files of origin `original` are what the original's code made the port's mixer play (below).
* `NAME.pixels`: the same picture without the surface's address, one line each 100 frames (P6-12,
  `docs/ORACLE.md`).
* `NAME.saves`: hash, size and name of each file the game wrote, for the scenarios that save (P6-12).

```
cargo build --release -p rising-lands -p rl-tool
target/release/rl-tool replay all           # every scenario against its hashes
target/release/rl-tool validate all         # the difftest of the fixtures, and every replay twice
target/release/rl-tool audio-hash all       # does the mixer play the same in two runs
target/release/rl-tool record NAME          # NAME.rec, .hashes, .audio, .pixels (and .saves) of a new scenario
```

`RL_INSTALL`/`RL_DISC` must point at the PT-BR release. Runs use fresh user directories under
`local/replay/` (logs there too).

**Rules profile** (P6-14). A script with a `rules fixed` line is recorded with `RL_RULES=fixed`, and the recording
says `rules fixed` in its header; a recording without the line is of the `original` profile, as all older ones are.
`rl-tool` sets `RL_RULES` from the recording, and the game refuses a replay under the other profile. A `fixed`
baseline shows that behaviour is **unchanged**, not that it is the original's: its origin in `BASELINES` is `fixed`
and every match says so. Record one only where the profiles differ.

The `.rec` and `.hashes` files up to P5-09, and those of `m01-movie-mode` (P5-10) and of P6-01, were made by the original exe in
the emulator, ports off (git tag `emu-final`, `docs/ORACLE.md`): they are what a port has to match, and `record` does not write
over them. A scenario recorded since holds what the ports did when it was made, so it only shows that
behaviour has not changed. Re-recording one of the original's needs the owner's go-ahead.

48 of the `.audio` files are the original's: byte for byte the output of `rl-tool audio-hash` with ports off in P5-08's
`emu` build (2026-12-13, `batches/P6-11.md`). The mixer under them is the port's (the original used DirectSound).
The rest are what the ports played at `p6-base`. A scenario recorded before P6-11's build gets its file from
`rl-tool audio-hash NAME`: copy `local/replay/NAME/audio-a.txt` to `scenarios/NAME.audio`.

`BASELINES` lists every `.rec`, `.hashes`, `.audio`, `.pixels` and `.saves` with its sha256 and origin, and `tools/baselines.py` (in `ci-local.sh` and CI)
fails on a changed, missing or unlisted one (`docs/ORACLE.md`). After `record`: `python3 -I tools/baselines.py --add --origin ports`.

| scenario | frames | what it does |
|---|---|---|
| `menus` | 1182 | credits, multiplayer provider list, single player, load game (empty), new game, briefing, mission 1 start |
| `m01-build` | 2700 | mission 1: place a building, send units to the food pile, move units, let the clan work (was `m01-5min`, 6000 frames, which reached nothing more) |
| `m01-thief` | 2600 | mission 1: a building finished at once (`instant on`), a clan-1 thief spawned and ordered to steal food, then a second one technology |
| `m03-research` | 3000 | mission 3: one or two technologies of each area researched (`tech`) |
| `m05-ai-4min` | 6000 | mission 5: AI executor run 20x on clans 1-3 twice (`aiexec`); 3 min 20 s |
| `m05-script-a` | 1200 | mission 5: the AI script's calculation, alliance and waiting steps called from the debug console with argument blocks poked into memory |
| `m05-script-b` | 1600 | mission 5: the script's building, site and research steps, as `m05-script-a` |
| `m05-script-c` | 1100 | mission 5: the AI script's squad steps and helpers called from the debug console with argument blocks poked into memory (as `m05-script-a` and `-b`): squads made, filled, trimmed, released, waiting, and their orders |
| `m05-script-d` | 1052 | mission 5: the script's resource steps (fields, mines, scrap), as `m05-script-a`; buildings 4 and 5 given to clans 2 and 3 for the calls |
| `m05-script-e` | 1111 | mission 5: the script's war steps (strengths, battles, defence orders, targets), as `m05-script-a`; buildings poked to towers and to one that trains soldiers for the calls |
| `m04-diplomacy` | 2600 | mission 4 (the batch asked for mission 6, which has no rival clan buildings): proposals of clan 0 to clans 1 and 2 (`diplo`), their answer scripts (`aiexec`) |
| `m04-trade` | 5600 | mission 4: two barters opened by clan 1 (debug-console `call` of `0x463317`), the barter screen opened with its button and its rows clicked; trade 1 (AI wishes poked to 5 food) is settled, trade 2 (AI wants units) runs out after OK |
| `m04-trade-calls` | 1400 | mission 4: a barter opened by clan 1, then debug-console `call`s of the trade slot, side, wanted, offer, partner and countdown helpers (`0x4611e6`, `0x461e6e`, `0x4622a9`, `0x462d89`, `0x4612fe`, `0x46153a`, `0x461ce5`, `0x461621`, `0x4663d6`) with several argument values, and the partner clicks `0x46361d`, `0x466a09` called directly |
| `m01-accessors` | 1400 | mission 1: 65 leaf accessors of the units, groups, research, lists, sections, map and misc modules, called through the debug console with small register values (0, 1, 2, 3); none of them was entered by another scenario |
| `m01-groups` | 1300 | mission 1: six units spawned near building 0, then the group action (`0x4438d8`) called on the first eight unit indices with both mode registers (ebx and edx); reaches the group path that no other scenario enters |
| `m01-p3045` | 1300 | mission 1: four units spawned, then the unit mood drift (`0x447b2f`) on unit indices 0-7 and the building alternate progress (`0x41cec4`) on indices 0-3; the movie functions are not here (see P3-045 Result) |
| `m01-p3046` | 1200 | mission 1: four units spawned, then the squad orders (0x473xxx), group command, crew step, trade wants and the other P3-046/P3-047 leaves called with small register values; the wreck (0x41effd) is in it but its difftest fails on fixture 0 |
| `m22-waves` | 5000 | mission 22 playing on with no input |
| `save-load` | 2388 | mission 1: place a building, save to slot 1 (Esc, Salvar), move a unit, load slot 1 |
| `m01-overlay` | 3060 | mission 1: building 0's alternate progress word poked up in steps, then its anchor tile image stepped through the 19 images the map draw dispatches on, so the building overlay (`0x40323c`) draws every kind the caller passes |
| `m01-calls` | 1400 | mission 1: debug-console `call`s of guest functions no other scenario reaches (building-region split and join, primary surface lock, unit queries and setters, a group list filled and emptied); the unit tables are freed at the end (`0x441ade`) |
| `m01-orders` | 1100 | mission 1: debug-console `call`s: a type 4 unit spawned by building 0 and tended by it (`0x4249de`), clan table fields set (`0x428878`), unit orders no other scenario gives (`0x445083`, `0x445307`, `0x445947`, `0x4459c4`) |
| `m01-resume` | 1154 | mission 1: debug-console `call`s: units of types 7, 6 and 4 spawned, the free-tile searches next to a unit (`0x44330c`, `0x44512e`), the nearest building searches (`0x4538fa`, `0x4539f3`), every case of the order resume (`0x45315f`), building 0 taken off the map (`0x41b78f`) |
| `m01-way` | 1100 | mission 1: debug-console `call`s of the make-way check of a tile (`0x443470`): a clan 0 and a clan 1 unit spawned, the check on each one's tile, again at once, and on an empty tile |
| `m01-panel` | 1100 | mission 1: the unit info panel (`0x4408b7`) for a spawned unit, drawn through debug-console `call`s, so its title goes through the filled glyph draw (`0x45b4fd`) |
| `m01-marks` | 1055 | mission 1: building 0's marks drawn through debug-console `call`s: occupant and worker rows (`0x401729`, `0x40186c`), corner marks (`0x4022c8`), the rising scaffold (`0x402ee9`) at each level band, the work frames (`0x4024ac`, through `0x402738` and `0x402c98`) and the panel progress gauge (`0x401cc6`); each poke undone in its tick |
| `m01-draws` | 1085 | mission 1: unit and building draws through debug-console `call`s: the type 0x11 unit (`0x41209d`) at each height band, the unit draw (`0x411147`) per owner class, flag bit and overlay or ring type, building 0's work frames (`0x4029d0`) per frame set and its member rows (`0x401a70`) per kind; unit 0's record is poked at its address in this run (0x1225efe0), each poke undone in its tick |
| `m01-kinds` | 2600 | mission 1: twelve builders found buildings of kinds 3, 5-8, 0xa, 0xb, 0xe, 0x11-0x14 (`call 4454ce`), seen as rising sites until `instant on`, then a type 9 unit sent into each (`call 445b10`); a wall and the kind 0xc over it, a clan 1 catapult next to the clan 0 turrets, clan 1 soldiers, a few fields poked (kind 0xc level, kind 0x14 progress, type 18 count), six buildings collapse (`call 41eddf`); reaches the building kind step (`0x4268d4`) for every kind and draws sites and collapses (`0x407dd3`) |
| `m01-work` | 2600 | mission 1: a storage built and claimed, then gatherers of types 7 (quarry), 5 (food) and 6 (markers) set to work (`call 444ebd` with the store mode poked, `call 4457d3`), unloading into the building or onto a tile; reaches the work step (`0x44bc74`) of types 5, 6 and 7 |
| `m01-movie-mode` | 2400 | mission 1 (P5-10, recorded by the original in an `emu-final` checkout on 2026-12-18): F11 twice (mode switch `0x40f645` through the window procedure), building idle checks (`call 420c4b`), the event movie `INCEND` opened from the debug console (`call 4580d4`, name at 0x10000000) and played to its end, then `LABO1` cut short by a click |
| `m01-lists` | 1343 | mission 1: debug-console `call`s of 97 ported functions no other scenario reaches, mostly what the input handler (`0x429278`) and the command executor (`0x45edc0`) call: units of nine types spawned and put on the clan lists (`0x4741cd`), the list scans and squad orders (`0x4721f9`-`0x4741cd`), unit kind tests, unit and building steps and queries, overlay map and view rectangle helpers, research, diplomacy, the player id table, AI helpers, the free-tile searches, a cast of each section (`0x473510`), all research unlocked, the storage ended; type 0xe is left out (its sound faults in mission 1) |
| `m01-free` | 809 | mission 1: debug-console `call`s of the building info panel (`0x401040`), the linked unit draw (`0x402da2`), a scroll offset, a message pop and building 0's first group unit sent out (`0x41da6f`); then the mission abandoned (Esc, Abandonar a missão), the mission frees `startup_free_mission` (`0x474f8c`) would run called one by one on the main menu, the CD closed, and the game quit (Sair; the recording ends on that frame, before the shutdown, which `menu-quit` covers) |
| `m01-files` | 700 | mission 1: debug-console `call`s of the file paths no input reaches, with paths written into guest memory by `str`: the saved diplomacy copy (`0x46dee5`), a file opened, sized (`0x4584bc`) and closed, temp file names (`0x48c86b`), `chdir` (`0x48c4fa`) to a missing directory and the game directory, the open-map dialog (`0x4408c8`, cancelled: the host's `GetOpenFileNameA` returns 0), the map loader (`0x46c5e3`) on a missing map, a multiplayer map and mission 1's map |
| `m01-win` | 894 | mission 1 won by script: stock 100, a storage founded in the objective zone (`instant on`) and claimed, the victory message left with Enter, so the input handler checks the next mission's map (`0x46c08c`) and mission 2's briefing loads |
| `m01-flee` | 1100 | mission 1: units with poked states and targets sent to shelter (`call 453b84`, state 0x13) and put straight into states 2-6, 0x10-0x14, 0x17, dead and leaving; raises replay coverage of the unit step `0x45442c` from 3480 to 6476 of 10260 bytes |
| `m01-input` | 678 | mission 1: the input handler (`0x429278`) called from the debug console with the pointer, mouse flags, cursor mode and the thing under the pointer poked, one case a tick: tiles, units, buildings, cursor modes, spells, zones, the slot row. With it, `m01-keys` and the other scenarios the replays reach 12332 of the handler's 12444 bytes |
| `m01-keys` | 934 | mission 1: the keys of the input handler (`0x429278`): Shift, Ctrl, Alt, Delete held over units, buildings and the ground (the two clicks of every gathering order), E, Space, the arrows, Enter, X, the group digits |

| `m02-run`, `m06-run` .. `m21-run`, `m23-run` .. `m25-run` | 1000 each | P6-14: each mission no other scenario plays loaded, the computer clans' executor run once on clans 1-3, then left alone |
| `m06-fixed` `m18-fixed` `m24-fixed` | 1000 each | as the `-run` of that mission, `fixed` rules: the wave timers of the map (C29) |
| `m12-fixed` | 1000 | as `m12-run`, `fixed` rules: the order of the computer clans' targets (C25) |
| `m01-store-fixed` | 2000 | mission 1, `fixed` rules: gatherers deliver with the stock far over what the store holds (C38), then the store is taken down (C33, C34, C37). Under `original` this input hangs the game (C38, C26), so it has no twin |
| `m07-leave-fixed` | 894 | mission 7, `fixed` rules: farm, market and store left with a click and a double click each, heard beside the sound of the click (C34) |
| `m24-waves-fixed` | 1300 | mission 24, `fixed` rules: the count of the monsters' orders poked to 50 with 5 alive; waves come until 50 are alive (C40) |
| `m01-thefts-fixed` | 2438 | `save-load` under the `fixed` rules with the thefts left poked before the save (C28) |
| `skirmish-cirque` | 3400 | P6-48: a skirmish against three clans; builder and farmer sent off, the research area chosen on the objectives page |
| `skirmish-massif` | 3400 | P6-48: two clans, all technologies, monsters (the first wave brought forward) |
| `skirmish-champs` | 2600 | P6-48: one clan, won (its buildings change hands), back to the main menu, then mission 1 |
| `skirmish-crane` | 3400 | P6-48: two clans; saved, loaded, started again from the pause menu |
| `skirmish-alibaba-fixed` | 2800 | P6-48: three clans, `fixed` rules, lost (the player's units removed), back to the main menu |

Missions other than 1 are loaded by setting the campaign counter (`0x496fe4`) while the mission 1
briefing shows; the game then loads that mission's map.

`mp-pair/` (MP-01) holds pairs of scripts, `NAME.host.script` and `NAME.join.script`, for `rl-tool mp-pair`: two
headless copies on loopback (the only runs that open sockets; not part of `validate`), compared step by step on
the shared state. `idle` (300 steps, no input; `idle-fixed` the same under `fixed`), `cmds-fixed`, `ahead-fixed`, `ahead-drift-fixed` and `ai-drift-fixed` (P6-78, C55: orders sent ahead, how far changing, a repair in between), `cmds` (select, move, build, attack, trade, train, both ways),
`ally` (C16), `ai-places` (P6-48: computer clans that build, 18000 steps), `ai-ally` and `ai-long` (MP-03: an alliance with a computer clan, `fixed` rules since MP-06), `ai-ally-orig` (the same under `original`, 3000 steps), `hostquit` (C15), `seed` (drift source 2), `build` and `rules` (a join refused), and of P6-69 `nova` (a battle and a nova), `vehicles`, `spells-fixed` and `alike-fixed` (C51: a gate, water in view, an alliance proposal), and of P6-71 `barter-fixed` (C53: two barters to their end, the host's and the joiner's), `barter-cases-fixed` (closed, both at once, goods gone, attacked), `barter-ai-fixed` (with a computer clan), `barter-leave-fixed` and `barter-hostquit-fixed` (a player leaves in the middle) `past-fixed` (C52, C53: what the joiner played before), and of P6-77 `rally-fixed` (C54: rally points set, changed and cleared by both players; colonists into a barracks, into one that nobody is in, to tiles; trained units; the target taken down), and of P6-80 `rally-empty-fixed` (a farm that sends out those inside, an empty barracks that keeps its point, taken back by the same clan, then by the other), and of P6-86 `queue-fixed` (C56: both players queue units for two barracks each; shared, taken out, repeated, waiting for stock and colonists, one barracks taken down) and `queue-drift-fixed` (a queue that differs on the joiner's machine, repaired by the resync). P6-84 adds `chat` (the players write to each other with the front end on, under `original`) and `chat-barter-fixed` (the first barter of `barter-fixed`, click by click, while both write) and `chat-rally-fixed` (R typed in the line chooses no rally point). P6-88 adds `look-fixed` (one player changes how he looks at the game: F11, the view's keys, the small map, the menu, a moved list), `look-drift-fixed` (repairs while he does; his view stays) and `reused-fixed` (C57: an attack on a unit whose number a new one has taken when the order runs). A debug console command acts on one copy only: a pair that changes the game by one gives it on both sides at the same step. They have no `.rec` or `.hashes`.
| `m01-p3048` | 1200 | mission 1: four units spawned, then the building rise step (`0x421387`), barter accept (`0x466533`) and stream close (`0x48c80b`) called through the debug console with small register values |
| `mp-lobby` | 594 | multiplayer screens on the offline network: a session opened, the map list, messages received in its lobby (`dp`), left; the closed session listed and joined, and its game started by the host's message |
| `mp-game` | 380 | multiplayer game on the offline network: a session opened, two players join (`dp`), the game starts on ALIBABA.NET and runs on queued records of each player until they leave |
| `menu-quit` | 166 | main menu: the game quit (Sair): the quit message ends the main loop and the shutdown runs to the exit, which is the last frame |
| `m01-quit` | 451 | mission 1 quit by the main loop's quit byte (`0x49a059` poked), with the error flag set: the shutdown frees a loaded mission and shows the error box; ends like `menu-quit` |
| `menu-remove` | 260 | main menu: the runtime's `remove` (`0x48ebf1`) through debug-console `call`s: a file made there and deleted, again when it is gone, and an installed file, which the host keeps |
| `menu-alt-tab` | 60 | main menu: the window procedure (`0x4181a1`) called with ALT+TAB (`WM_SYSKEYUP`, TAB), which no host input event sends; reaches `0x43ee21` |
| `menu-sound` | 120 | main menu: bank P's only raw sound (key `0xf0500`) requested through debug-console `call`s of `0x48aa79`, with two duplicates stopped while they play (`0x48c070`, `0x48adb3`); then bank P poked to be held in memory (`0x48c1a8`) and the sound's record poked to stereo ADPCM (`0x48ba96`), paths no sound of the game takes |
| `m01-work2` `m01-work3` `m01-work4` | 1820 each | mission 1 (P6-01, `tools/gen_work2.py 420 0x600N N`): as `m01-work`, then two units each of types 7, 6, 13 (a vehicle) and 5 and 420 one-step debug-console `call`s of the work step (`0x44bc74`), each after poking the unit's state, mode (0-2), counter, tiles, load and the tick counter |
| `m01-work5` | 5200 | mission 1 (P6-01): as `m01-work` with the two type 5 units as type 13 (a vehicle), and a second round of six gatherers of types 7, 6, 13 and 5 with the store modes 1 and 2 |
| `m01-step1` .. `m01-step4` | 1560 each | mission 1 (P6-01, `tools/gen_step.py 140 0x700N N`): 18 units of types 1-17 and 140 one-step `call`s of the per-unit step (`0x45442c`) each, after poking state (+2), order, targets, flags, counters, tiles and building 1's owner (`0x49a1e0`); the owner of a unit is put back to clan 0 after a call as a unit of clan 0xc8 faults the original's draw |
