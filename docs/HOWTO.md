# Setting up your copy of Rising Lands

This repository contains **no game data**. You supply the disc image; `rl-tool` extracts it. Rising Lands is
still the property of its rights holders (Microïds). Check that you may use a copy where you live; the project
neither ships nor hosts the game.

The `rising-lands` binary plays the game with the ported Rust code: it reads your `RISING.EXE` for its data, and
runs none of its code (see `PLAN.md`). No C toolchain is needed. The emulator that ran the original code during
the port is gone since P5-09; `ORACLE.md` says how to get it back.

## 1. Get the disc image

The Portuguese (Brazil) release is preserved at <https://archive.org/details/risinglandsbr>.
Despite the usual "ISO" name, the item is a **BIN/CUE pair**, not an `.iso`. You need both files:

| file | size (bytes) | SHA-1 |
|---|---|---|
| `RISING_LANDS_BR_.BIN` | 705418896 | `801e7a9bd00954c281f23767568222b23f3c4981` |
| `RISING_LANDS_BR_.CUE` | 210 | `00b9fcafc786e7e8bab915bcbe98f1601ccc1a2f` |

```sh
mkdir -p ~/rising-lands && cd ~/rising-lands
curl -LO https://archive.org/download/risinglandsbr/RISING_LANDS_BR_.BIN
curl -LO https://archive.org/download/risinglandsbr/RISING_LANDS_BR_.CUE
sha1sum RISING_LANDS_BR_.BIN RISING_LANDS_BR_.CUE      # macOS: shasum -a 1; Windows: certutil -hashfile <file> SHA1
```

Keep the two files side by side with the same base name: `rl-tool` finds the CUE next to the BIN
to cut out the CD audio tracks.

The disc is a Mode 2/2352 data track (the game files) followed by two audio tracks (the music).
Mounting it normally gives you only the data track, so use `rl-tool` below rather than copying
files by hand; otherwise the music is missing.

If you only have an `.iso` from somewhere else, it will not work: a plain 2048-byte-sector ISO has
no audio tracks and is not the raw 2352-byte layout `rl-tool` reads.

## 2. Install the build requirements

**Rust** through <https://rustup.rs>. The version is pinned in `rust-toolchain.toml` and rustup installs it
on first use. Sound output (cpal) needs **ALSA** on Linux: `libasound2-dev`. On Windows (WASAPI) and
macOS (CoreAudio) no extra library is needed. The window, input and graphics (winit, wgpu, softbuffer) need
no system library to build.
`rl-tool` needs none of these.

## 3. Build

```sh
git clone https://github.com/pedro-walter/rising-lands-rust.git
cd rising-lands-rust
cargo build --release -p rl-tool
```

## 4. Extract the disc

From the repository folder (adjust the path to where you saved the BIN):

```sh
cargo run --release -p rl-tool -- disc ~/rising-lands/RISING_LANDS_BR_.BIN original
```

This creates `./original/`, which is git-ignored:

```
original/
  INSTALHD/      RISING.EXE, RISING.INI, RISING.RUL, sprites, screens, sounds
  WORLD/         the mission maps
  EVENTS/
  FONTE.FNT, TICKONE.WAV, MANUAL.TXT, ...
  track02.raw    CD audio (music)
  track03.raw
```

You should see `extracted N files` and `extracted 2 audio tracks`. The DirectX redistributable
folder on the disc is skipped on purpose; it is not needed.

Check the program file: every address in this repository is for exactly this `RISING.EXE`.

| file | SHA-1 |
|---|---|
| `original/INSTALHD/RISING.EXE` | `741fbeea594be19527a647e99bf017c99f2777d1` |

## 5. Point the tools at it

| variable | meaning |
|---|---|
| `RL_INSTALL` | the `INSTALHD` folder |
| `RL_DISC` | the extracted disc root |
| `RL_USERDIR` | where saves and options go (never into the extracted disc) |

```sh
export RL_INSTALL="$PWD/original/INSTALHD" RL_DISC="$PWD/original"
```

`tools/setup-re.sh` (section 10) reads `RL_INSTALL`; the game reads all three.

## 6. Play

```sh
cargo run --release -p rising-lands                    # reads RL_INSTALL and RL_DISC
cargo run --release -p rising-lands -- --new-game      # skips the movies and clicks into mission 1
cargo run --release -p rising-lands -- --skirmish CRANE --rivals 2 --level hard    # a skirmish against computer clans
cargo run --release -p rising-lands -- <INSTALHD dir> <disc root>
```

`--skirmish MAP` (P6-48): MAP is CIRQUE, MASSIF, CHAMPS, CRANE or ALIBABA. `--rivals 1` to `3` (default 3); `--level easy`, `normal` (default) or `hard`, or the
rivals' start stock as `FOOD/STONE`; `--all-tech`: everybody knows everything (default: researched in play); `--monsters` (default: none).
For play there is JOGO PERSONALIZADO in the one-player menu; its last choice is in `skirmish.txt` in `RL_USERDIR`.

Host keys: F1/F2/F3 game speed 1x/1.5x/2x, `Ctrl +`/`Ctrl -` the frame rate in steps of 5, F10 the
options (volumes, screen, rules; saved in `options.txt` in `RL_USERDIR`), `Alt+Enter` full screen, `Alt+W`
WASD scrolling, the key left of `1` the debug console (`docs/re/DEBUG.md`). F11 is the game's own
800x600 / 640x480 switch. In a network game `T` opens a line to write to the other players (P6-84): Enter sends, Esc cancels, 60 letters; the keys are the
game's again when it closes, and the mouse always is. Launch flags and other variables: `docs/FIXES.md` F17-F21.

Rally points (rules `fixed`, C54): select a building of yours that trains units (barracks, sanctuary, circus, monasteries, market) or a farm, click the
flag behind the portraits in the panel or press R, then click the place on the map where its new units shall go. A farm can also send its colonists into a building of
yours or an empty one. A click on the building itself takes the point away; the right button cancels. The dots and the flag show while the building is selected.

Production queues (rules `fixed`, C56): select a building that trains units (not a farm) and click a portrait in the panel once for each unit, up to 20, also while it
trains or before you can pay. All your buildings of that type share the queue. It shows above the bar: first what is in training, with its progress, then what waits; the number on
a big portrait is how many of that unit wait. A right click on a small waiting portrait takes it out. The button with four arrows, left of the row, repeats the
last unit once the queue is empty: bright with its lamp lit is on.

| variable | meaning |
|---|---|
| `RL_FPS` | game ticks per second (default 30) |
| `RL_SECS` | stop after this many wall-clock seconds |
| `RL_SCALE` | `fit` (default, aspect kept), `integer` (whole multiples) or `stretch` |
| `RL_RENDER` | `auto` (wgpu, softbuffer if no GPU adapter) or `cpu` (softbuffer) |
| `RL_FULLSCREEN` | start in full screen (borderless, on the current monitor) |
| `RL_WASD` | start with WASD scrolling on |
| `RL_GRAB` | keep the pointer inside the window (not on macOS) |
| `RL_MODS` | the folder of mods, instead of `mods` in the user directory (`docs/MODS.md`); empty: no mods. Recordings and replays ignore mods |
| `RL_RELAY` | the relay server for network games (`host` or `host:port`, port 47625 if left out), over the line `relay=` in `options.txt`. None by default (section 11) |
| `RL_RULES` | the rules of this run, over the player's saved choice: `original` (exactly what the 1998 game computes), `fixed` (its agreed bugs fixed: `docs/FIXES.md` C22-C41) or `fixed-no-c40` (`fixed` without the monster-wave fix). In a network game every player needs the same ones. Saved games load under all. A recording carries its rules, and its replay needs the same here |

Each campaign has a folder in `campaigns/` in `RL_USERDIR` (F30, P6-51): `1`, `2` and so on for those made in the menu (NOVA CAMPANHA), `0` for the saves from before. In it are the ten slots (`save1.sav` to `save9.sav`, `save0.sav`), `missionNN.sav` (the start of each
mission) and `autoNNNNNN.sav` (the last three autosaves). A `saveN.sav` in `RL_USERDIR` itself, from a build before P6-44, shows as the campaign
JOGOS SALVOS DE ANTES, and stays as it is. CONTINUAR CAMPANHA loads any of them. A deleted
campaign is in `campaigns/.deleted/`; move its folder back to `campaigns/` to have it again. An older build sees only the files in `RL_USERDIR` and `campaigns/0/`.
JOGAR DE NOVO UMA MISSAO (P6-52) makes a new campaign with copies of the `missionNN.sav` up to the chosen one; the old folder is only read. A folder `campaigns/.new/` is what is left when the game stops in the middle of that: no campaign, and the next one made so clears it away.
Skirmishes have ten slots of their own in `skirmishes/` in `RL_USERDIR` (P6-48), also those started by `--skirmish` for play, and the last three autosaves beside them (P6-74). One saved in a campaign's slots by an older build is listed under JOGO PERSONALIZADO too; its file stays as it is.

The first time the game is started for play it asks which rules to use (`original` or `fixed`) before the main menu; the answer is kept in
`options.txt` (`rules=`, `c40=`) and is for campaigns to come: while a campaign is played, F10 shows and changes the rules of that campaign (`rules=` in its
`campaign.txt`), from its next load or mission on. `campaign.txt` also says under which rules each save was made (`save=`); a save it does not list, from an older build,
is taken to be made under `rules-of-unlisted-saves=`, the rules the campaign had when a build with this list first played it. A line `rivals=` gives the number of rivals (0 to 3) a save of mission 9 was made with, which picks
its map when the mission is begun again (P6-64); an older build keeps the line and does not use it. Without `RL_RULES`, headless and scripted runs use `original`.

### Recordings of a player's games (P6-46)

In a window each mission, skirmish and loaded game is recorded from its first frame until the player leaves it, unless F10 says no (`Gravar partidas`, `record=` in `options.txt`; it counts from the next game). `RL_RECORD_GAMES=0` turns it off for a run;
`--record` or `RL_RECORD_GAMES=1` turns it on whatever F10 says, and is needed for a headless run. They go to `recordings/` in `RL_USERDIR`, one file `partida-*.rlgame` each: the last five are
kept, none over 100 MB (it ends there, the game goes on) and none under 10 seconds. A file with another name (`guardada-*` when kept from the menu) is never deleted by itself. One that is being written ends in `.part`; if the game crashes, the next recording completes it.

They are listed, watched, kept and deleted under GRAVAÇÕES in the one-player menu. A playback runs on a machine of its own while the menu's waits. Keys: space pauses, left and right change the speed (1x, 2x, 4x, 8x; no sound above 2x), Esc leaves; nothing else reaches it.
The speed is the watcher's: F1-F3 pressed in the recorded game do not change it.

`--play FILE` plays one back, exactly, with no input but the recording's. It ends with `Fim da gravação` (the picture stays until the window is closed; headless: exit code 0), or stops and says so when the game does not go as recorded (exit code 1).
Refused, with the reason: another build, `RISING.EXE`, game file or mod, and rules that `RL_RULES` forbids. The player's saves are neither read nor written.

A recording holds data of the game (its state in memory at the start): it is for your own disk, not for sharing, and never to be committed. Not to be confused with the tests' recordings (`RL_RECORD`, `RL_REPLAY`), with which neither flag works.

Headless, `RL_PLAYER_FEATURES=1` is needed to record. `RL_RECORDING_CHECK=N` notes the hashes of state and screen every N frames instead of every 150; with 1 the playback compares every frame.

```sh
RL_PLAYER_FEATURES=1 RL_RECORDING_CHECK=1 RL_TICKS=3000 cargo run --release -p rising-lands -- --mission 5 --record
RL_HEADLESS=1 cargo run --release -p rising-lands -- --play $RL_USERDIR/recordings/partida-....rlgame
```

### Scripted and headless runs

| variable | meaning |
|---|---|
| `RL_HEADLESS` | no window or audio device |
| `RL_SCRIPT` | `time:command[:args]` entries separated by `;`; implies headless |
| `RL_TICKS` | stop after this many ticks; implies headless |
| `RL_SECS` | stop after this many seconds. Headless: `RL_SECS` x `RL_FPS` ticks (`RL_TICKS` wins). On its own: a windowed run timed by the wall clock |
| `RL_SHOT` | PNG written when the run stops; implies headless |
| `RL_WAV` | write the audio to this WAV file; implies headless |
| `RL_AUDIO_HASH` | headless runs: write a line per tick to this file, `<hash> <peak>` of the mixer's output (peak 0: silence). Off unless set, and never part of `.hashes`; `rl-tool audio-hash` uses it to check that the mixer plays the same in two runs |
| `RL_REALTIME` | pace a headless run at `RL_FPS` ticks per second |
| `RL_FRONTEND` | with `RL_PLAYER_FEATURES=1`: a headless run with a window's panels (F10, the campaign screens), to try and to picture them. The script's keys and clicks go through them. Not in recordings and replays; the copies of an `mp-pair` may have them |

A script time is in seconds (`1.5`) or ticks (`45t`). Commands: `move x,y`, `click x,y`, `rclick x,y`,
`dclick x,y`, `key vk` (decimal virtual-key code), `shot path`, `quit`, `text letters` (typed text, only with `RL_FRONTEND`), and the diagnostics `dbg command`,
`mem addr:len`, `find a,b`, `bld`. Clicks and keys are released automatically.

```sh
RL_SCRIPT="300t:click:400,296;12:shot:local/menu.png;13:quit" cargo run --release -p rising-lands -- --skip-intro
```

Headless runs are unpaced: they go as fast as the host allows, and "seconds" mean ticks / `RL_FPS` (30 by
default). Movies and the game's `GetTickCount` still follow the wall clock, so without `--skip-intro` a
scripted time lands at a different point of the intro than in a paced run. Set `RL_REALTIME=1` to pace it.

## 7. Look at the assets

```sh
cargo run --release -p rl-tool -- dump original/INSTALHD local/png           # screens and sprites as PNG
cargo run --release -p rl-tool -- map original/INSTALHD original/WORLD/MONDE01.ETA local/map.png   # terrain
```

`local/` is git-ignored. Converted files are still game data: do not share or commit them.

## 8. If something goes wrong

| symptom | cause and fix |
|---|---|
| `error: sector beyond image` or no files extracted | The BIN is truncated. Compare its size and SHA-1 with the table above and download again. |
| No `extracted 2 audio tracks` line | The CUE is missing or not next to the BIN with the same base name. |

## 9. Optional: check your setup

```sh
cargo test --workspace                                # needs no game data
RL_DATA=original/INSTALHD cargo test -p rl-assets     # decodes the real assets in your copy
```

The second command is a good proof that the extraction is complete.

## 10. Reverse-engineering environment (porting only)

Skip this unless you are porting functions (`PORTING_GUIDE.md`). It needs Linux on x86_64 (on Windows use
WSL2, below), `bash`, `curl`, `unzip`, `tar`, `python3`, about 2 GB of disk and a few minutes.

```sh
tools/setup-re.sh                    # exe taken from original/INSTALHD
RL_INSTALL=/path/to/INSTALHD tools/setup-re.sh
```

It checks the exe's SHA-1, downloads Ghidra 12.1.4 and a Temurin JDK 21 (pinned, checksums verified),
imports and analyses the exe, applies the names of `inventory/` (`tools/ghidra/ImportNames.java`), writes
the decompilation to `local/decomp.c` and the disassembly to `local/disasm.txt` (both read by
`rl-tool slice`) and checks that `inventory/functions.csv` matches it. Running it again only repeats the
export and the check; rerun it after a batch has named functions, so the next slices show the names.
`--reanalyze` rebuilds the Ghidra project; `--inventory` rewrites the CSV, keeping the status columns.

Everything it produces is derived from the game: it stays in `local/` (git-ignored) and must not be shared.
To open the project in the Ghidra GUI, run `local/tools/ghidra_12.1.4_PUBLIC/ghidraRun` and open
`local/ghidra/rl.gpr` (close it before running the script again).

Ghidra cannot keep a project under a hidden directory (any folder starting with `.`, such as a git
worktree under `.claude/`). In that case, or to share one environment between checkouts, set `RL_LOCAL`:

```sh
RL_LOCAL=/path/to/main-checkout/local RL_INSTALL=/path/to/INSTALHD tools/setup-re.sh
```

`rl-tool slice` reads the same `RL_LOCAL` (default `local/`).

**Windows:** run `wsl --install` once, then follow this section inside the Linux shell. Clone the repository
into the Linux file system (not under `/mnt/c`, which is slow); `RL_INSTALL` may point to a `/mnt/c/...`
folder. **macOS and ARM** are not supported by the script: the Ghidra release has no decompiler binary for
them.

## 11. Network games through a relay server

Without a relay the host of a network game must be reachable: same network, UPnP, or TCP port 47624 opened by hand. With one, both sides only connect
outwards (P6-50). The server knows nothing of the game and keeps nothing.

```sh
cargo build --release -p rl-relay
target/release/rl-relay                          # this machine only, 127.0.0.1:47625
target/release/rl-relay --listen '[::]:47625'    # everyone (IPv4 too, on Linux); TCP port 47625 must be open
target/release/rl-relay --help                   # the usage: rooms, connections, traffic a day, log
```

Each player sets the address: a line `relay=example.org` in `options.txt` in `RL_USERDIR`, or `RL_RELAY=example.org`. The host's lobby then shows
`Código da partida: XXXX-XXXX`; who joins types it where the address is asked. That question comes when no game is found on the local network.
The direct ways work as before.

As a service (systemd, `/etc/systemd/system/rl-relay.service`), without rights, disk or privileged ports:

```ini
[Service]
ExecStart=/usr/local/bin/rl-relay --listen [::]:47625
DynamicUser=yes
ProtectSystem=strict
ProtectHome=yes
PrivateDevices=yes
NoNewPrivileges=yes
RestrictAddressFamilies=AF_INET AF_INET6
MemoryMax=256M
TasksMax=2000
LimitNOFILE=8192
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

The traffic is not encrypted: names, chat, commands and the code can be read on the way and by whoever runs the server. A code is an invitation:
only give it to people you would let into your game.

To test over a relay on this machine: `rl-tool mp-pair --relay [--delay MS] [--uneven MS] [--vanish STEP] NAME`; `--delay`, `--uneven` and `--vanish` work without `--relay` too. A copy that goes on for two minutes after the other has ended fails the pair (not with `--vanish`).
