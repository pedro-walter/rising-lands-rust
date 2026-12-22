# The one-click installer

`crates/rl-installer` builds `rising-lands-installer`, a single file with the game inside. It holds **no game data**:
at install time it downloads the disc image, unpacks the assets and sets everything up, so that playing is one
click afterwards.

## What it does

1. Downloads `Rising-Lands_Win_PT_ISO-Version.zip` (475 MB) from MyAbandonware (`mdyv-rising-lands`). The link is a
   page: a first request sets a cookie, a second one redirects to a short-lived file URL. The download resumes
   after an interruption (`download/rising-lands.zip.part`).
2. Cuts `RISING_LANDS_BR_.BIN` and `.CUE` out of the zip (the same pair as the archive.org reference disc,
   `docs/HOWTO.md`) and extracts the files and CD audio with the same code as `rl-tool disc`
   (`crates/rl-tool/src/disc.rs`, included by path).
3. Checks `RISING.EXE` against the SHA-1 the whole port is for; any other release is refused.
4. Puts the game binary, a copy of the installer (for uninstall) and an icon in `bin/`, then deletes the download.
5. Adds start-menu shortcuts: **Rising Lands** and **Uninstall Rising Lands**.

The banner picture and the icon come from the MyAbandonware screenshot, fetched at run time; they are not in the
repository (game art). Without network the window shows no picture, but the install needs the network anyway.

## Where things go

| | Windows | Linux |
|---|---|---|
| base folder (the game's user directory, so saves land there too) | `%APPDATA%\rising-lands` (Roaming) | `$XDG_DATA_HOME/rising-lands`, else `~/.local/share/rising-lands` |
| game files | `<base>\disc\` (`INSTALHD`, `WORLD`, `track02.raw`...) | `<base>/disc/` |
| game binary, installer copy, icon | `<base>\bin\` | `<base>/bin/` |
| shortcuts | `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Rising Lands\` (`.lnk`) | `~/.local/share/applications/rising-lands.desktop` (with an "Uninstall" action) |

The shortcuts run `bin/rising-lands <base>/disc/INSTALHD <base>/disc`. `RL_USERDIR` overrides the base folder.

## Options

```
rising-lands-installer                 the window (Install and play / Play, Reinstall, Uninstall)
rising-lands-installer --uninstall     remove the game and shortcuts; saves in the base folder stay
--cli                                  no window, progress on stdout
--zip <file>                           use a zip you already have instead of downloading
--dir <folder>                         another base folder
```

## Building

```sh
cargo build --release -p rising-lands
RL_GAME_BIN=$PWD/target/release/rising-lands cargo build --release -p rl-installer
```

Without `RL_GAME_BIN` the installer looks for `rising-lands` next to itself (fine for development).
`.github/workflows/release.yml` builds both platforms and publishes the files when a `v*` tag is pushed.
Linux needs, at run time, a desktop session (X11 or Wayland, OpenGL) and ALSA for the game.

## Status

Unit-tested: paths, the download (against a server on the loopback: cookie round, resume, short answer, cancel),
zip handling, disc refusal, a whole install from a small stand-in disc, shortcut text, icon, uninstall, the command
line, and the window driven without a display. `system.rs` holds what the tests replace (addresses, game binary,
installer file, menu folders), so they write only into temporary folders and use no outside network. Checked by hand on Linux: the
window opens, the site hands out the file with a range request. **Not yet checked:** a full install end to end,
the Windows `.lnk` shortcuts and the Windows build running (the Windows target compiles and passes clippy).
