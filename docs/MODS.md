# Mods: a player's guide

A mod is a folder with files that the game reads instead of its own. The installed game is never changed: take the mod away and
everything is as before.

## Install a mod

1. Find the game's user folder, the one with your saved games:
   * Linux: `~/.local/share/rising-lands`
   * Windows: `%APPDATA%\rising-lands`
   * macOS: `~/Library/Application Support/rising-lands`
   * or the folder that `RL_USERDIR` names, if you set it.
2. Make a folder `mods` in it, if there is none.
3. Put the mod there, unpacked, as a folder of its own.
4. Start the game again. Mods are read once, when it starts.

```
rising-lands/
  mods/
    better-sounds/
      SOUND/A.HED
      SOUND/A.SND
    my-rules/
      RISING.INI
      WORLD/MONDE03.TXT
```

Inside a mod, files have the same names and folders as in the game: what is in the game's `INSTALHD` folder goes at the top of the mod
(`RISING.INI`, `GRAPHICS/`, `SOUND/`, `WORLD/NET/`), and so does what is on the disc (`WORLD/`, `EVENTS/`, `TICKONE.WAV`). Capital or small letters make
no difference. A mod only needs the files that it changes.

**Turn a mod off:** add `.off` to its folder's name (`my-rules.off`), or move the folder out of `mods`. To start once without any mod, set `RL_MODS`
to nothing (`RL_MODS= rising-lands` on Linux and macOS). `RL_MODS` can also name another folder to use instead of `mods`.

## Two mods with the same file

Mods are taken in alphabetical order and **the later one wins**, file by file. To choose, rename the folders: `10-rules`, `20-my-rules`.

A file of the game that you put in the user folder yourself (outside `mods`) goes before every mod.

## What can be replaced

| files | what they are |
|---|---|
| `RISING.INI`, `MONSTRE.INI` | units, buildings, costs, research; the monster waves |
| `RISING.RUL` | how computer players think |
| `EVENTS.INI`, `TEXTES.TXT`, `WORLD/MONDEnn.TXT` | messages, menus, mission briefings |
| `WORLD/MONDEnn.ETA`, `WORLD/NET/*.NET` | mission maps, network maps |
| `GRAPHICS/*.CMP`, `*.PIE`, `*.LZS`, `TABLEAU.COL`, `COULEUR.MAP`, `FONTE.FNT` | sprites, full-screen pictures, colour tables, letters |
| `SOUND/*.HED` with `SOUND/*.SND` | sounds; the two files of a bank belong together |
| `EVENTS/*.FLC`, `EVENTS/*.AVI` | movies |
| `TRACK02`, `TRACK03` as `.FLAC`, `.OGG` or `.RAW` | music; the form may differ from your disc's |

Files must be in the game's own formats. Pictures as PNG and sounds as WAV do not work yet.

The main menu is two files: `MENUPRIN.PIE` is the picture behind, and the parts that move over it (chain, scale, wheel) are sprites in `GRAPHICS/MENU.CMP`. A mod that replaces only the picture
keeps the game's moving parts.

What a mod **cannot** do:

* replace the program (`RISING.EXE`), your saved games or your options;
* add files that the game does not have, such as a new network map;
* use files outside its own folder. Links (shortcuts) are not followed.

## Did it work?

The game lists the mods when it starts, in the text it prints: start it from a terminal to see it.

```
mods: "old-rules.off" is off
mods: NOT USED: "my-rules/RISNG.INI": the game has no such file
mods: RISING.INI from "my-rules"
```

There is a line for every replaced file and for every file that was left out, with the reason.

**Broken files.** The game checks sprites, pictures, maps, sound banks, colour tables and the start of movies and music. One that is damaged or does not fit is left
out, and the next mod's file or the game's own is used. Some things it cannot check: wrong numbers or missing lines in the text files, the ends of a map
file, a damaged movie, the sounds inside a bank. The game reads those as they are: it can look or sound wrong, stop or hang. Turn the mod off then.

**Saved games.** A save keeps the map and the units, but not the rules in `RISING.INI`, the texts or the pictures: these come from the mods you have when
you load it. Keep a campaign's mods as they are until you finish it.

## Network games

All players need the same mods, sounds and pictures too. Someone whose replaced files differ cannot join, and is told that the
game files are not the same. Only the files count: the names of the mod folders do not matter.

## For people who make mods

* Only share files you made yourself. The game's own files, changed or not, belong to its owners.
* This version of the game corrects some mistakes in the Portuguese texts while it reads them. It does not touch the text of a mod. If you start from
  `EVENTS.INI` or a briefing, take the corrected copy from the folder `.textfix` in the user folder (it is there once the game has shown the text).
* The texts are in the Windows-1252 encoding, not in UTF-8.
* A `.CMP` archive must keep its number of sprites, and the tiles in `BLOCS.CMP` are 32 by 32. Full-screen pictures keep their size.
* The formats are described in `docs/re/FORMATS.md`.
