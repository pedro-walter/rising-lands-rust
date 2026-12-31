# Rising Lands file formats (reverse-engineered)

Status legend: **done** = decoder in `rl-assets` and verified against every file on the disc.

## Disc
`RISING_LANDS_BR_.BIN/.CUE`: track 1 is `MODE2/2352` ISO 9660 (data in each sector at offset 24, 2048 bytes);
tracks 2-3 are CD audio. `rl-tool disc` extracts it (skips `DIRECTX/`). The ISO has both primary (upper-case
8.3) and Joliet names; we read the primary ones, so the engine must resolve paths **case-insensitively**
(the exe asks for e.g. `\Graphics\Blocs.cmp`).

## Global game palette — done
There is one 256-colour palette for the whole game: the `CMAP` chunk of `CHARGE.LZS`.
Index 3 is magenta `(255,0,255)` and is used as an in-art colour key in some tiles.
The palette embedded in `.PIE` files is **not** used for display.

## `.CMP` sprite archives (`INSTALHD/GRAPHICS/`) — done
`u16 count`, then `count` x `{u16 w, u16 h, u32 size, u8 data[size]}`. Little-endian.
Data is a token stream over a `w*h` row-major raster (tokens may wrap rows):
`b < 0x80` skip `b` transparent pixels; `b >= 0x80` copy next `256-b` bytes as palette indices.
Sprite counts: BLOCS 1345 (32x32 terrain tiles), BUILDING 611, CREATURE 1920, INVENTE 72, MENU 40,
OTHERS 4517, TROOPS 2848, VEHICULE 915. Sprites have no hotspot/offset field in the file;
animation frame grouping lives in the exe tables (TBD).

## `.PIE` screens — done
`"Pie"`, `u16 w`, `u16 h`, `u16 ncolors(=256)`, `768` bytes RGB palette (ignored), then PackBits
(`n<0x80`: copy n+1 literals; else repeat next byte `257-n` times). All are 800x600.
`TITRE.PIE` == `MENUPRIN.PIE`.

## `.LZS` screens — done
`"LZSS"`, `u16 w`, `u16 h`, `"CMAP"`, 768 byte RGB palette, `"FORM"`, `u32 len` (LE), then Okumura LZSS
(4096 window, initial write pos 4078, flags LSB-first, 2-byte ref = 12-bit offset / 4-bit len-3).

## `.ETA` scenario maps — terrain done, rest TBD
Loader is `FUN_0046c2cf` (the savegame loader `FUN_0046b88d` is a different layout: `"SAV"`+version digit).
Map is 256x256 cells; the playable area sits in the top-left corner (mission 1 is ~70x65), the rest is filler.
Offsets: `0x00000` 64K byte layer (first row overwritten by `"V0.3"`), `0x10000` 128K `u16` BLOCS tile index
(row-major, 32x32 px per cell, top-down — not isometric), `0x30000` 64K ASCII terrain class (loader maps
`'6'`->`'B'` and sets the matching byte in layer 3 to 1), `0x40000` 64K layer 3. After 0x50000: per-clan
records, buildings, units (TBD). Render with `rl-tool map`. Tiles drawn magenta / labelled "TEMP" are
markers (editor/special objects), not terrain.
Savegame (`FUN_0046b88d`/`FUN_0046ac02`) order: 4x[64K,64K,64K], 128K, 64K, 64K, 64K, 3x16K, 80 bytes.

### Our own data behind a saved game (P6-41, not the original's)

Only when there is something to say; any other save is the original's to the byte. It begins where the original's data end; the original's loader (`0x46b88d`) reads by
sizes and closes the file without a look at what follows, the slot list (`0x46bb3b`) reads the first 0x24 bytes. `crates/rl-game/src/savegame/extra.rs`; numbers are little-endian,
checksums CRC-32.

| bytes | what |
|---|---|
| 8 | `RL+DATA` and 0x1a |
| 4 | version of this form: 1 |
| 4 | length of all sections |
| 4 | checksum of the 16 bytes before |
| per section: 4, 4, 4 | tag, length of the content, checksum of tag, length and content |
| | the content |

* A section that this build does not know is left out, with a notice, and the next save is without it: kept, it would speak of a game that has gone on without it. The file itself stays as it is.
* Damage anywhere (cut, a wrong checksum, a tag twice, a content that is none), or a later version: all of the block is left out, with a notice; the game loads. What follows the block is not looked at. A file cut within the first 8 bytes of the block loads without a notice.
* A content that changes its form gets a new tag.
* `RALY`, the rally points (C54, P6-77), 8 bytes each in the order of the buildings: the building (u16), its clan (u8), what the target is (u8: 0 a tile, 1 a building), the tile (`y<<8 | x`) or the building (u16), and the tile where that building stands (u16; 0 for a tile).
* `PROD`, the production queues (C56, P6-86), in the order of the clans and building types, one byte each: the clan, the type of building, whether it repeats (0 or 1), the type of the last unit whose training began (0xff for none), the number of units that wait (at most 20), and the type of each, the next one first. A queue that says nothing is not written.
* `BORN`, the units and buildings made in the last 255 steps of a network game (C57, P6-88), 8 bytes each in the order of kinds and numbers: the kind (u8: 1 a unit, 3 a building), 0, the number (u16) and the turn from which a click can be meant for it (u32). Only in what a resync and the computer clans' messages send, never in a saved game.

## TBD
`.SND/.HED` (sound banks), `RISING.INI/.RUL/.SBL`, `EVENTS.INI`, `FONTE.FNT`,
`.FLC` (standard Autodesk FLC) and `.AVI` (use ffmpeg / a Rust decoder).

## Tooling notes
`RISING.EXE` is a Watcom-compiled Win32 binary (sections `BEGTEXT`/`DGROUP`), register calling convention,
which makes Ghidra's decompiler noisy. Ghidra 12.1 + JDK 21 live in `tools/` (gitignored);
`tools/scripts/ExportDecomp.java` dumps all functions to `tools/rising_decomp.c`.

## Rule files (`RISING.INI`, `MONSTRE.INI`, `EVENTS.INI`)

Latin-1 text, `[SECTION]` + `KEY=v1,v2,...`, `;` comments (French). `RISING.INI` holds
per-unit stats (`DEGAT` = 27 damage values indexed by target unit type, `RAYON`, `PORTEE`,
`FATIGUE`, `RECHARGE`, `TMPSRECRUTE`, `COUT*`, `BLINDAGE`, `NAME` = localized name),
buildings, spells and research. `BLINDAGE` is loaded (byte at `0x4965b9 + type*0x32`) but **never read**:
the only code touching it is the loader write at `0x44197d`, no pointer to the table exists outside the
name getter `0x441775`, so it is dead data. Damage is `DEGAT[attacker][target type]` + unit bonus + random, no armour.
`BONUSCAPITAINE` (`[DIVERS]`, 2) is added when `FUN_004500e4` (`0x4500e4`) finds a unit with the **same owner byte**
(+0) within 10 tiles (circle) of the attacker's tile (+0x7c). It does **not** test the unit type (the EAX=2 the caller
passes, probably "captain", is never used) and does not skip the attacker, so it looks like +2 for every hit (`AGRICULTURE0..18`, `MILITAIRE0..`). Parsed by `rl_assets::ini`.
`RISING.RUL` (the AI's script) starts with `RULE`, then at +8 the size of the strings, at +0xc u16 counts of nodes and of
commands; nodes of 0x14 bytes (the first four unused), a u16 first node per command, the strings. `RISING.SBL` (the
exe's symbol names) has every byte inverted: pairs of u32 (offset from `0x401000`, offset of the name in the file), ended
by -1. `tools/script_nodes.py` reads both.
