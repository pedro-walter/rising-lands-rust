# Reverse-engineering notes

Copied from `rising-lands-re/docs` on 2026-11-28 (commit `a998bb2`). That repository holds the emulator
these notes were verified with. Paths in these files that mention `rl-emu`, `machine.rs` or `debug.rs`
refer to it; in this repo the code moves to `rl-hybrid` / `rising-lands` (batch P0-02).

| file | contents |
|---|---|
| `FORMATS.md` | disc, palette, CMP, PIE, LZS, ETA, INI rule files |
| `EMULATION.md` | how the exe runs under Unicorn; Win32 behaviours; sound banks; multiplayer |
| `DEBUG.md` | debug console, env vars, **guest memory map** |
| `AI.md` | clan AI, black clan waves, grudges, alliances, carry-over, map variants, research growth |
| `THIEF.md` | the thief: order, roll, odds, resource and tech theft |
| `OBJECTIVES.md` | objective table format and all 25 missions; victory/defeat |
| `TRANSLATION_NOTES.md` | PT-BR translation candidates (review with the owner) |
| `TESTING.md` | the test approach in rising-lands-re |
