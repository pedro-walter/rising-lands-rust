# Rising Lands in Rust: start here

Goal: replace every line of `RISING.EXE` (Microïds, 1998, Watcom C) with Rust that behaves the same, so
the game is easy to change. It runs on Linux, Windows and macOS and reads the player's own disc data.
The repo holds no game data, executable or decompiler output (`ASSETS_AND_LEGAL.md`).

## Strategy

Replace functions one at a time inside the running game, not rewrite from scratch. Steps 1 to 4 are done
(P0 to P5): the game is Rust only, and the emulator is gone.

1. Start from the emulator (`rl-emu`, Unicorn), which already plays the game exactly.
2. Port one guest function at a time. A hook at its entry runs the Rust version on the same guest memory
   and returns to the caller as if the original had run.
3. Check every port automatically: a **difftest** replays recorded calls and compares memory and registers;
   a **lockstep replay** compares the whole game state every tick.
4. When no emulated code runs any more, drop Unicorn. The same Rust code then runs on a flat byte array.
5. Only after that, refactor towards ordinary Rust data structures.

The game stays playable after every batch, so a regression points at one function.

## Phases

| phase | what | exit criterion | batches |
|---|---|---|---|
| P0 | Bootstrap: workspace, CI, import the existing crates | `cargo test` green on Linux/Windows/macOS CI; plays like `rl-emu` | 3 |
| P1 | New platform layer (winit + wgpu + cpal), SDL2 removed | parity checklist in `FIXES.md` §Host passes | 4 |
| P2 | Porting infrastructure: exact inventory, `#[port]` hooks, memory views, difftest, lockstep replay, agent tooling | one real function (the RNG `0x4704dc`) ported, difftested and replay-verified | 7 |
| P3 | Port the game code, bottom-up, in generated batches | every `game` row in `functions.csv` is `ported` | ~45-55 |
| P4 | Host cut-over: ported code calls Rust services directly; native main loop (done 2026-12-11) | no import stub is reached in the scenario runs | 11 + AI script |
| P5 | De-emulation: flat memory backend, Unicorn removed (done 2026-12-14; plan: `docs/P5_PLAN.md`) | `cargo run` plays all scenarios on the flat machine, default build without Unicorn; replays identical | 9 |
| P6 | Idiomatic refactor, opt-in rule fixes, mods, features | ongoing | open |

Batches live in `batches/` (see its README). P3 batches are cut by `tools/plan_batches.py` from the
inventory, so they always reflect what is ready.

## Where we are

`docs/HANDOFF.md`: current status, how batches are run and validated now, and the next work in order.
`docs/P5_PLAN.md`: how the emulator was removed and what was lost with it; `docs/ORACLE.md`: what still checks the port.
Multiplayer: `docs/MULTIPLAYER_PLAN.md`, batches MP-01 .. MP-05.
P5's loop keeps the original's frame and pacing (P4 decision Q2), not `rl-platform`'s fixed tick that older text mentions.

## Where the detail is

`docs/PLAN_DETAILS.md` holds the full reference, unchanged from the old plan:

* the inventory and what the existing crates already give us
* P3 ordering (bottom-up, by address, the giant functions table, the C runtime batch)
* coverage tracking
* the decisions table (winit, wgpu, cpal, Unicorn, memory model, original behaviour)
* risks and how the plan handles them
* effort and agents
* what the player gets along the way
