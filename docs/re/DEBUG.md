# Debug console and tooling

Press the key **left of `1`** in the window (`~` on a US keyboard, `'` on ABNT2; matched by position) to open the console (Enter runs, Esc closes). From scripts use
`RL_SCRIPT="45:dbg:res comida 500"`. Launch flags: `--skip-intro`, `--new-game` (mission 1), `--mission N` / `--map <MONDEnn.ETA>` (mission N: the campaign counter at `0x496fe4` is set to N while the
mission 1 briefing shows, and the game loads that map; checked for missions 3, 5, 6 and 22 by P2-06).

| Command | Effect |
|---|---|
| `res` | show the stockpile; `res <metal\|comida\|pedra\|all> <n> [player]` sets it |
| `instant [on\|off]` | buildings finish the moment a builder starts them |
| `tech` | researched count per area; `tech <agricultura\|militar\|civil\|religiao> <n> [player]` researches up to `n` (applies each effect through the game's own function) |
| `spawn <type 0-25> [x y] [player]` | creates a unit (default: next to the first building) by calling the game's own unit init; it looks in direction 1 (0, a wrong picture, in recordings and replays: they were made with it) |
| `tab <addr> <stride> <n> [deref]` | dump the non-empty records of a table |
| `owner <from> <to> [type]` | gives every building of clan `from` (only type `type` if given, 9 = wall) to clan `to`. Allied buildings cannot be attacked, so in mission 23 `owner 3 2 9` hands the 365 allied green walls to yellow |
| `ents` | list the entity table (buildings) |
| `peek <hex> [n]`, `poke <hex> <v> [1\|2\|4]` | read/write guest memory |
| `str <hex> <text>` | writes `text` (words joined by one space) and a 0 at that address, e.g. a path to pass to `call` |
| `rally`, `rally <building> <x> <y>`, `rally <building> no <building>`, `rally <building> nada` | lists the rally points (C54, `fixed`), sets the one of a building of yours to a tile or a building, clears it; the order goes through your command record, so in a network game to everyone |
| `queue`, `queue <building> add <unit type>`, `queue <building> del <place>`, `queue <building> repeat <on\|off>` | lists the production queues (C56, `fixed`) with what is in training and what waits; puts a unit in the queue of the building's type, takes out the one at a place (from 0), switches the repeat; the order goes through your command record, as with `rally`, one a step |
| `clas` | the four player records: controller, ally mask (each clan has its own bit), attitude towards each clan |
| `att <a> <b> [v]`, `ally <a> <b> [0\|1]` | read/set how much clan `a` likes `b` (-50..50), and clan `a`'s own ally bit for `b` |
| `grudge <a> <b> <event>` | fire one of the 22 goodwill events (`a` feels it, `b` caused it); see `docs/AI.md` |
| `diplo <proposer> <ai>` | what a messenger of `proposer` entering the sanctuary of the AI clan `ai` does (starts the AI's answer script) |
| `purge [clan]` | removes every unit of that clan (default 4, the black clan) like a spent thief (`FUN_00457058`, state 0) and resets the wave bookkeeping; clears the monster flood of a save made before the queue fix (`docs/AI.md`) |
| `steal <unit slot> <building slot> <0-3>` | orders that unit to steal from that building as the thief command does (0-2 resource metal/food/stone, 3 technology); the unit walks over and rolls on its own. See `docs/THIEF.md` |
| `aiexec <clan> [n]` | run the AI command executor on that clan's task list `n` times (the clans 1-3 only reach it after minutes) |
| `dp join <id> [name]`, `dp left <id>`, `dp lost`, `dp host` | puts a DirectPlay system message (player created, player destroyed, session lost, now host) at the end of the local receive queue, as if received; never sends anything. Recorded by lockstep like every command. Numbers in hex |
| `dp cmd <from> <command> [args...]`, `dp msg <from> <to> <bytes...>` | the same for a player's message: a clan's one-command record of a frame, or any bytes |
| `skirmish MAP [1-3] [easy\|normal\|hard\|FOOD/STONE] [tech] [monsters]` | starts a skirmish (P6-48), from the main menu, the one-player menu or the mission page only |
| `rules`, `rules <original\|fixed\|fixed-no-c40>` | the rules of the running game; changes them at once and repairs nothing, for trials (`batches/P6-53.md`). Refused in network games, recordings and replays |
| `snap`, `diff`, `diff up` | memory snapshot and what changed since (`up`: u16 words that grew, re-arms itself) |
| `save FILE` | writes what a saved game would hold now to FILE (a host path); the game does not change (P6-44) |

Env vars: `RL_LOG_SLOW` (host calls > 5 ms, late frames), `RL_LOG_INI=<section substring>` (INI reads with the
caller); `RL_WATCH=addr:len` + `RL_WATCH_MOD=stride:offset` logged guest writes with a short call stack (emulator only, see below).
Script commands: `dbg`, `find a,b`, `mem addr:len`, `bld`.

Caveats found on 2026-12-21:
* Loading a save with `call 46b88d <slot>` in a running mission is **not** the same as a load from the menu: the
  "Missão 15 (9)" save came back without green's sanctuary and most of its units. To look at a save headless, click
  through the menu (`400,296` main menu, `400,320` "Carregar jogo", then the slot's line, 25 px apart from `y=296`).
* `RL_WATCH` / `RL_WATCH_MOD` went with the emulator: the flat machine ignores them. `RL_NATIVE_LOG=1` counts only the
  calls made by address, so a port that other ports call directly in Rust can show 0 calls while it runs.

## Memory map found so far (guest addresses)

* Stockpile: 8-byte entries at `0x4e2ea8`, index `player*4 + kind` (0 metal scraps, 1 food, 2 stone); current amount is the u16 at +2 (cap 9999).
* Entity table (buildings): 1000 slots of `0x114` bytes at `0x49a0c8`. +2 tile (`y<<8|x`), +4 owner (200 while under construction),
  +5 state (0 free, 2 under construction, 4/5 idle), +8 type (2 sanctuary, 3 storage, ...), +0xa build progress (u16, counts up by 2 to
  the u16 at `0x495d90 + type*0x34`; reaching it finishes the building).
* Research definitions (from `RISING.INI`): 30 items per area, 12 bytes each, areas at `0x50817c`, `0x5082e4`, `0x50844c`, `0x5085b4`
  (agriculture, military, civil, religion). Per-player progress: bytes at `0x5080f4 + player*16 + area`, total at `0x50871c + player`;
  `FUN_00470f98(AL=player, EDX=item, BX=area, ECX=1)` applies an item's effect.
* Unit stats from `RISING.INI`: 0x32-byte records at `0x4965ae` (26 unit types); recruit time at +0.
* Game speed/menus: screen id byte at `0x4e2f78`, frame counter `0x508f7c`.
* Units: pointer at `0x4e19a0` to 0x114-byte records (slot 0 unused). +0 owner, +1 type (0-25), +2 state (7 idle), +8/+0x7c/+0x7e tile (`y<<8|x`).
  `FUN_00457b87(EAX=slot, EDX=tile, CL=type)` initialises a unit; training completion (`FUN_00420e4c`) then calls `0x457122`, `0x4530fd`, `0x44fe42`, `0x445fbc(EAX=slot, EDX=tile)`.
* Building training: +0x74 active flag, +0x7a queue, +0x8c progress (done at recruit time * 100).
