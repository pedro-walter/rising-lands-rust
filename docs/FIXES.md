# Fixes and improvements

Everything the emulator (`../rising-lands-re/crates/rl-emu`) changed compared with the original, plus the
candidates found while reverse-engineering. Each item has an ID. Ported code refers to it as
`fixes::F07`, commit messages say `fix F07`, and an item is moved to "done" when the Rust version
carries it.

Two kinds of change:

* **Host fixes** do not change game rules (frame pacing, input, files, network transport). They are
  always on.
* **Rule fixes** change what the simulation computes. They are off in the `original` rules profile and
  on in the `fixed` profile. Multiplayer peers must agree on the profile. Difftests and lockstep replay
  always run with `original`.

## Already in rl-emu: carry over

| ID | kind | what | in rl-emu | how to do it natively |
|---|---|---|---|---|
| F01 | host | **Frame limiter.** The original loop had no cap, so on modern hardware it ran far too fast. The game is held to `RL_FPS` ticks/s (30 by default, `Ctrl +`/`Ctrl -` in steps of 5) | first empty `PeekMessage` waits for the next frame deadline | `rl-platform` fixed-tick loop; one game tick per step; render can be decoupled |
| F02 | host | **Game speed** F1/F2/F3 = 1x/1.5x/2x. F4 (the original frame-skip toggle) is swallowed | frontend | tick rate multiplier |
| F03 | rule-neutral bug | **Thief crash** when the pointer re-enters the window while stealing: `FUN_0041a4f4(0xffff)` indexed far outside the building table | zero pages mapped up to `0x1800000` (the patch at `0x41a4f4` was deleted in P5-03) | building accessors bounds-check: out-of-range ids (1000 and up) answer `0xff` in AL without reading the table; the port `0x41a4f4` (P3-001) does the same. Out-of-range writes are logged and dropped |
| F04 | rule (corruption) | **AI action-queue overflow.** The black-clan pending queue at `0x50ae80` accepts 50 records but the wave table starts after 16, so with more than 16 squads it overwrote the table: hundreds of monsters, pathfinder clogged | (the `cmp` patches at `0x47aad2`/`0x47ab1a` were deleted in P5-03) | queue capacity 16 (`ai::waves::queue_order`, `QUEUE_CAP`). This is on in **both** profiles, because the original behaviour is memory corruption, not a rule |
| F05 | rule (corruption) | **Wave table rebuilt after loading a save** (old saves carry the corrupted table) | (the hook at `0x47b8b1` was deleted in P5-03) | in the save loader: `ai::waves::load_save` calls `rebuild_units` (P5-03; the port had left it out since P3-037). Both profiles |
| F06 | host/UI | **Silent tech theft.** A successful roll with nothing to steal showed no message. Now message 503 "O roubo não rendeu nada: não há tecnologia a roubar!" | `EVENTS.INI` text added through `Vfs::TEXT_FIXES` (the stub at `0x4562f3` was deleted in P5-03) | message call in the thief state (`units::unit_step::steal`, P5-03; the port had left it out since it went in); the string goes in a Rust-side string table, not by patching the install |
| F24 | text | **Research 103 text** ends "o SCORCHER está pronto para blaze!" (English word left in the PT-BR text). Now "pronto pra queimar!" | `Vfs::TEXT_FIXES` (`events.ini`) | text-fix table in `rl-host` VFS (the install is never modified) |
| F07 | text | **Mission 1 briefing** says "protect a cave", but the objective is a storage with 50 food and 50 stone | `Vfs::TEXT_FIXES` (`monde01.txt`) | text-fix table in `rl-host` VFS (keep the mechanism: the install is never modified) |
| F08 | host | **Multiplayer transport.** DirectPlay replaced by a TCP star with `TCP_NODELAY` and no per-message acks (that is what made the original slow), UDP LAN discovery on 47624, UPnP port mapping, a host-address prompt, `RL_JOIN`. MP-02: the protocol has a version (2); a joining peer sends its build (`RL_BUILD_ID` at build time, else the package version), rules profile and a hash of the game files the simulation reads (the exe, `RISING.INI`/`.RUL`, `MONSTRE.INI`, `WORLD\NET\*.NET`, as the user directory overlays them); the host refuses a peer that differs, with the reason in both logs and a toast on the joiner ("O ANFITRIAO RECUSOU: VERSAO OU ARQUIVOS DO JOGO DIFERENTES"; new message, owner confirmed 2026-12-13). A sync channel apart from the game's messages carries C18/C19 | `net.rs`, `dplay.rs`, `upnp.rs` | `rl-net`; once the net code is native, the DirectPlay message model can be replaced by a direct command channel |
| F09 | host | **Double click** is sent as `WM_LBUTTONDBLCLK`. The game raises its map-click flag only on that; without it settlers could not be ejected | frontend | the platform input layer synthesises double clicks with the OS double-click time |
| F10 | host | Mouse position clamped to the screen; latched clicks (short clicks are not lost between polls); short clicks scroll mission text reliably | win32 / frontend | input layer |
| F11 | host | Host-drawn cursor using the game's own pointer sprite; a host arrow where the game draws none (menus, bottom bar); the system cursor hidden | frontend | `Frame.cursor` |
| F12 | host | Writes go to a **per-user directory** overlay (saves, options); the install is read-only | `vfs.rs` | `rl-host` VFS |
| F13 | host | Paths resolved **case-insensitively** (the exe asks for `\Graphics\Blocs.cmp`, the disc has upper-case 8.3 names) | `vfs.rs` | `rl-host` VFS |
| F14 | host | Keypad digits mapped to virtual keys | frontend | key map table |
| F15 | host | `Alt+Enter` full screen; `F11` switches 800x600 / 640x480 (the game's own key) | frontend | platform |
| F16 | host | **F10 options panel**: volumes for music, builder's hammer (bank P type 7 class 0x25), effects, voices; on/off for edge scrolling and full screen; saved in `options.txt` | `options.rs`, `audio.rs` (buffers tagged by sound bank; the hook at `0x48aad4` was deleted in P5-03) | the ports tag the next buffer through `ctx.host().dsound.loading` (P4-03; until then ports skipped the hook and every sound counted as an effect) |
| F17 | host | **WASD scrolling** (`RL_WASD`, `Alt+W`), `RL_GRAB` mouse grab | frontend | options + input |
| F18 | dev | Launch flags `--skip-intro`, `--new-game`, `--mission N` / `--map MONDEnn.ETA` | `main.rs` (the mission jump wins mission 1 with a full stockpile after setting `0x496fe4`) | native: load the campaign state for mission N directly, without playing through mission 1 |
| F19 | dev | **Debug console** (key left of `1`): `res`, `instant`, `tech`, `spawn`, `tab`, `owner`, `ents`, `peek`/`poke`, `clas`, `att`, `ally`, `grudge`, `diplo`, `purge`, `steal`, `aiexec`, `dp`, `snap`/`diff` (see `docs/re/DEBUG.md`) | `debug.rs` | port to the `rising-lands` binary. Commands call the Rust game functions instead of guest calls |
| F20 | dev | Headless scripting: `RL_HEADLESS`, `RL_SCRIPT` (`move/click/rclick/dclick/key/shot/dbg/find/mem/bld/quit`), `RL_SHOT`, `RL_SECS`, `RL_TICKS`, `RL_WAV`, `RL_REALTIME` (`HOWTO.md` section 6) | `rl-platform` `headless.rs`, `main.rs` | headless platform backend; script times are **ticks** (seconds mean ticks / `RL_FPS`) and runs are unpaced. Movies and the guest `GetTickCount` still use wall-clock time |
| F21 | dev | Diagnostics: `RL_LOG_SLOW`, `RL_NETLOG`, `RL_NATIVE_LOG` (calls per port). The emulator's own (`RL_LOG_CALLS`, `RL_TRACE`, `RL_WATCH`, `RL_DUMP`, `RL_STACKDUMP`) went with it (P5-09) | various | keep what still makes sense in the hybrid. In Rust code, use `tracing` targets instead |
| F22 | host | Small host overlay (5x7 font) for network prompts and toasts | `overlay.rs` | reuse; later draw with the game font (`FONTE.FNT`) |
| F23 | text | **Mission 11 briefing** summary says "cruzar os pântanos", but no objective checks the swamps (1 discovery and 50 food only). The bullet is removed | `Vfs::TEXT_FIXES` (`monde11.txt`) | text-fix table in `rl-host` VFS (the install is never modified) |
| F24 | text | **Mission 12 briefing** summary says "penetrar no bloco inimigo", which no objective checks. The bullet is removed | `Vfs::TEXT_FIXES` (`monde12.txt`) | same table as F23 |
| F25 | text | **Mission 14 briefing** summary says "50 blocos de pedras", which no objective checks (food >= 100 only). The stone is removed from the bullet | `Vfs::TEXT_FIXES` (`monde14.txt`) | same table as F23 |

Emulator-only workarounds that disappear with native code (no need to port): yielding at the message pump
instead of CPU timeouts, `GetAsyncKeyState` yield (the Enter hang), heap quarantine, stub
`last_hooked`/`skip_once`, `PM_NOREMOVE` handling.

## Candidates: found in RE, not fixed yet

Decide with the project owner before changing any of these. Rule fixes go in the `fixed` profile only.

| ID | kind | finding | source |
|---|---|---|---|
| C01 | rule | `BLINDAGE` (armour) in `RISING.INI` is loaded and never read: damage ignores armour | `re/FORMATS.md` |
| C02 | rule | `BONUSCAPITAINE` (+2) is applied when **any** unit of the same owner is within 10 tiles, the attacker included, and the unit type is not checked: effectively +2 on every hit | `re/FORMATS.md` |
| C03 | rule | Tech theft compares the **victim's** current area but rewards the **thief's** current area; it does not check a maxed-out area | `re/THIEF.md` |
| C04 | rule | Allies can be robbed with no alliance consequence | `re/THIEF.md` |
| C05 | rule | A thief clan without a storage destroys the victim's goods and gains nothing | `re/THIEF.md` |
| C06 | rule | Stealing a tech resets the thief clan's own research progress, and stolen techs do not count towards objectives or AI growth | `re/AI.md` |
| C07 | rule | Grudge event 8: destroying any building sets **every** pair of clans to -50 | `re/AI.md` |
| C08 | mod | AI tuning comes from a stubbed `GetPrivateProfileInt` (`0x47fc54`, the missing `\Ia.INI`); reading a real `Ia.INI` gives modders the knobs | `re/AI.md` |
| C09 | data | Mission 22: one spawn point fires every 60 s with every group (every other interval in the 24 maps is ≥ 300 s) | `re/AI.md` |
| C10 | data | Briefing and objective table disagree: mission 14 (50 stone not checked), 21 (destroying the clans not checked), 18 (sanctuary not in the table) | `re/OBJECTIVES.md` |
| C11 | host | The RNG seed (`0x497164`) is not saved, so reloading before a roll gives a different result. Saving it would make reloads deterministic (needed for replay files anyway) | `re/THIEF.md` |
| C12 | text | PT-BR translation errors: `[VOLEUR]` thief named `ARQUEIRO`, `DELL'ORSO`, untranslated `FOURMI`/`ARAIGNEE`, ... **Review with the project owner** | `re/TRANSLATION_NOTES.md` |
| C13 | UI | The one-sided ally toggle (command 0x1d) skips the two-allies rule; check whether the interface reaches it | `re/AI.md` |
| C14 | host | Build-click lag (frames overran 160-370 ms in emulated code). No longer reproduces in rl-emu; recheck in the native build | memory notes |
| C15 | host (crash) | **Session lost during a multiplayer game crashes the exe**: it releases the DirectPlay object, then receives from it again (access violation at `0x46ceaa`). Reproduced with all ports off by the debug command `dp lost`; that the host leaving triggers it in real play is inferred. Owner (2026-12-10): fix later, when multiplayer is tested. **Fixed in MP-01 (ports on)**: the original switches clan 0's screen, so the host faults and a joiner whose host leaves waits forever in `await_records` (`0x45ea7c`, seen with `rl-tool mp-pair hostquit`); the port sends the local player to screen 2 and stops waiting. Ports off keep the original | `batches/P4-04.md` Result |
| C16 | host (crash) | **Allying in a network game faults the exe**: `toggle_ally` (`0x4637e0`) opens a movie with no name for the local player (`open_movie(0)`), a read at address 0 (`0x45813d`, seen ports off with `rl-tool mp-pair ally`). The ports read 0 there (per-byte policy) and go on with an empty name, so ports on it works; P5's flat backend must keep that or check the name. Whether Windows 9x faulted there is not known. **Owner (2026-12-13): fix it, play no movie when there is no name** (pausing a network game for a movie is pointless). **Done in MP-05, ports on, network games only** (as C17, `Backend::deselect_by_command`): `toggle_ally` opens no movie when it would be the nameless one; single player and the `original` profile open it as before (name 0 reads as empty, so it does not fault there) | `batches/MP-01.md` Result |
| C17 | multiplayer (drift) | **A right click deselects locally without a command**: it changed the own clan's unit lists and unit `+0xbd` on one peer only, so the peers' shared state drifted (C19 then resynced it). **Done in MP-04, ports on, network games only** (a host-side multiplayer fix, no rule change in single player): `input::mode_keys` (when `Backend::deselect_by_command`: the sync is on in a network game) puts command 0x3 (deselect all, existing, no new protocol) in the own record instead of deselecting at once; every copy, the local one included, deselects when the command comes round (about two steps later, nothing a player sees). Single player and the `original` profile are untouched. **Before the fix a command could act on a stale selection**: after a right click the clicker's copy had nothing selected but the others still held the units, so a send-to-tile (0x5) or any order on the selection moved units on the other copies only | `batches/MP-04.md` Result |
| C18 | multiplayer (drift) | **Seeds at a network game's start** (drift source 2, MP-01's `seed` pair). **Done in MP-02** (`rl-hybrid/src/netsync.rs`, ports on and off alike): when the lobby gives way to the game the host sends its game seed (`0x497164`) and AI seed (`0x498db4`) and its map file's hash; every peer waits for them (at most 20 s) and takes the seeds; a different map is logged (the check then resyncs it). **On by default, owner confirmed 2026-12-13**; `RL_MP_SEEDS=0` turns it off. Nothing a player sees | `batches/MP-02.md` Result |
| C19 | multiplayer (drift) | **Desync check and resync.** **Done in MP-02**: every `RL_MP_CHECK_EVERY` game steps (30, about a second; 0: never) each peer sends the host a hash of its shared memory; the host logs a mismatch and (`RL_MP_RESYNC`, the host's setting) names a step two ahead; at its end the host sends its shared memory (about 2.5 MB, 130 KB compressed) and every peer writes it over its own. A player notices a pause of some tens of ms per resync on a LAN (longer on a slow link); nothing is shown. **On by default, owner confirmed 2026-12-13** (resync on, no message). Needs the same heap layout on both (else logged, not repaired) | `batches/MP-02.md` Result |
| C20 | multiplayer (feature) | **Computer clans in a network game, run by the host** (owner's request, 2026-12-11). **Done in MP-03, off by default**: a new F10 options row "CLAS DO COMPUTADOR EM REDE" (SIM/NAO, `net_ai` in `options.txt`; `RL_MP_AI=1` for the harness) on the host gives the clans nobody plays to the computer when the game starts: the host's start frame (C18) carries the mask, every peer sets those controllers to 2 before the mission loads (`ai::planner::init_clans` then sets them up alike) and shows a toast "CLAS DO COMPUTADOR: N (CALCULADOS PELO ANFITRIAO)" (new texts, owner confirmed 2026-12-13). Only the host runs their ticks (`tick::game`, `Backend::ai_tick_begin`): it logs where the tick writes, sends those bytes of the shared memory (local memory and the stack left out; seeds included) on the sync channel, and every other peer waits at the same point and writes them instead of running the AI. What the tick would tell a human on another peer (alliance messages, an alliance asked for) goes with it as a notice. The joiner's own setting is ignored. Ports on only (with `tick::game` or the AI in the guest both peers run the AI: C19 repairs the drift). The lobby still needs two players to start: owner (2026-12-13) keeps it so; default off confirmed. A single map against computer clans outside the lobby is a P6 feature | `batches/MP-03.md` Result |
| C21 | math (accepted, owner 2026-12-13) | **`fpatan` and `acos` round their `atan2` correctly** (`rl_mem::x87::atan2`, the same on every host). glibc's `atan2`, which the recordings were made with, is one ulp off the correctly rounded value for about 0.06% of small-integer pairs and about 0.15% of the `acos` operands (`misc_direction_index`). glibc's own result also depends on the CPU (its FMA variant differs from the plain one on 39 of 280,000 test pairs, checked with `GLIBC_TUNABLES`), so the old behaviour was not fixed even across Linux machines, and copying glibc is no target. No scenario reaches one (1352 calls agree on both paths), and the 45-degree diagonals, the only angles on a sector boundary, agree; so a player should see no change. Watch for odd behaviour in play. `P5-07` | `batches/P5-07.md` Result |

## Features planned for P6 (not fixes)

* Multiplayer without port forwarding: a small rendezvous/relay server (or QUIC with hole punching) in
  front of `rl-net`.
* Replay files (input trace + seed) once the lockstep replay exists.
* Mod folder: loose files override disc files (converted PNG/WAV/OGG accepted, see `ASSETS_AND_LEGAL.md`).
* Optional higher resolutions or widescreen. Needs the UI layout code ported first; explore only.
* Web build (wasm) after P5.
* Skirmish: one map against computer clans in single player (owner, 2026-12-13), instead of letting one human start a network game alone.
