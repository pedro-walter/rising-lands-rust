# Rising Lands in Rust: plan details

> The plan as written before the port. P0 to P5 are done and the emulator is gone (P5-09): what it says
> about Unicorn, hooks and emulated code is history. `ARCHITECTURE.md` describes the code as it is.

Reference for `docs/PLAN.md`: the full strategy, P3 ordering, decisions, risks and effort notes. Read
the section you need, not the whole file.

Goal: replace every line of `RISING.EXE` (Microïds, 1998, Watcom C, Win32 + DirectX 5) with Rust that
behaves the same, so the game becomes easy to change. It should run on Linux, Windows and macOS (x86-64 and
ARM64) and read the player's own disc data. The repository is public. It holds no game data, no executable,
and no decompiler output (see `ASSETS_AND_LEGAL.md`).

This plan builds on `../rising-lands-re`, which already has:

* `rl-emu`: runs the original exe on Unicorn with host Win32/DirectDraw/DirectSound/DirectPlay/MCI shims.
  The game is fully playable that way, single player and multiplayer, with several bug fixes (`FIXES.md`).
* `rl-assets` / `rl-tool`: decoders for CMP, PIE, LZS, ETA (terrain), INI, plus disc extraction, all tested.
* Reverse-engineering notes (copied into `docs/re/`): AI, thief, objectives, formats, memory map.
* A Ghidra export: 1,345 functions. 1,108 are game code (574 KB of `.text`, ~78k lines of decompiled C),
  191 are the Watcom C runtime (from `0x48d3c8` up) and 46 are import thunks. See `inventory/functions.csv`.

## Strategy: replace functions one at a time inside the running game

A rewrite from scratch was tried in `rising-lands-re`, and it was too slow: AI, pathfinding and 25
missions would have had to be rebuilt by hand before anything could be checked. This plan does the
opposite (OpenRCT2 took the same route):

1. Start from the emulator, which already plays the game exactly.
2. Port one guest function at a time to Rust. A code hook at the function's entry runs the Rust version
   on the same guest memory and returns to the emulated caller as if the original had run.
3. Check every ported function against the original automatically:
   * a **difftest** replays recorded calls and compares memory writes and registers;
   * a **lockstep replay** runs a recorded play session with Rust and original code side by side and
     compares the game state every tick.
4. When no emulated code runs any more, drop Unicorn. The same Rust code then runs on a plain byte array
   laid out like the guest memory.
5. Only after that, refactor towards ordinary Rust data structures, one subsystem at a time.

Why this approach:

* The game stays playable after every batch, so a regression shows up at once and points to one function.
* Batches can be tiny, independent and checked by machine. That suits many agents working in parallel
  with little context each.
* Save games and multiplayer keep working the whole time, because the memory layout does not change
  until phase 6.

## Phases

| phase | what | exit criterion | batches |
|---|---|---|---|
| P0 | Bootstrap: workspace, CI, import the existing crates | `cargo test` green on Linux/Windows/macOS CI; plays like `rl-emu` | 3 |
| P1 | New platform layer (winit + wgpu + cpal), SDL2 removed | parity checklist in `FIXES.md` §Host passes | 4 |
| P2 | Porting infrastructure: exact inventory, `#[port]` hooks, memory views, difftest, lockstep replay, agent tooling | one real function (the RNG `0x4704dc`) ported, difftested and replay-verified | 7 |
| P3 | Port the game code, bottom-up, in generated batches | every `game` row in `functions.csv` is `ported` | ~45-55 |
| P4 | Host cut-over: ported code calls Rust services directly, not Win32 import stubs; native main loop | no import stub is reached in the scenario runs | ~5 |
| P5 | De-emulation: flat memory backend, Unicorn optional then removed, exe read only for its data tables | `cargo run` plays all scenarios with `--no-default-features` (no Unicorn) | ~4 |
| P6 | Idiomatic refactor, opt-in rule fixes, mods, features | ongoing | open |

Each batch is described in `batches/`. P0-P2 batch files are written out in full. P3 batches are cut
by `tools/plan_batches.py` from the inventory, so they always reflect what is ready.

### P3 ordering

* **Bottom-up.** A function is ready when every game function it calls is already native, so Rust never
  has to call back into emulated code. This is the default because a nested guest call from a Unicorn
  hook is the riskiest piece of the hybrid (the emulator already had a crash from stopping the CPU between
  a hook and its `ret`). P2-01 showed nested calls work except when the guest callee can reach a yielding
  import or callback (message pump, window procedures, DirectPlay, exit; `docs/HYBRID.md` §2), so
  `plan_batches.py --any-order` can allow top-down work for functions that cannot reach those, for
  example porting a whole AI module that still calls an unported pathfinder.
* **By address.** Watcom links each source file contiguously, so the planner groups ready functions by
  address. A batch then tends to be one original `.c` file, such as the economy or the research code.
* **First wave: 443 leaf functions**, about 12 batches of 1,200 decompiled lines. Each wave unlocks
  the next level of the call graph (levels 0-12+ in the CSV).
* **Giant functions get their own batches** (`P3-G*`), split by switch case where possible:

| addr | decomp lines | known role |
|---|---|---|
| `0x42f214` | 5,703 | in-game screen / interface (largest) |
| `0x40323c` | 2,432 | ? |
| `0x407dd3` | 2,028 | ? |
| `0x429278` | 1,931 | contains the thief hover code (`0x429e89`), so it is probably the cursor/click handler |
| `0x43b30b` | 1,558 | ? |
| `0x45442c` | 1,528 | unit action state machine (thief case `0x17`) |
| `0x44bc74` | 1,213 | ? |
| `0x4268d4` | 1,041 | ? |

* **The C runtime** (191 functions, 26 KB; 36 are called directly by game code) is not ported line by
  line. Each routine the game uses gets a Rust equivalent with the same observable behaviour. That
  matters most for `sprintf` formatting, `strtol`/`atoi` edge cases and file I/O semantics. This is batch
  `P3-CRT`. The game's RNG is game code (`0x4704dc`, Park-Miller), not the CRT one.

### Coverage tracking

The inventory is the source of truth: `status` goes `todo → wip → ported → verified` (or `retired` for
dead code, `n/a` for thunks). `python3 -I tools/plan_batches.py status` prints progress by bytes. From
P2 on, `RL_COVERAGE=1` logs which guest functions actually ran in a session. P5 starts when the scenario
suite runs no emulated game code.

## Decisions

| topic | decision | why |
|---|---|---|
| language/edition | Rust stable, edition 2024, pinned toolchain in `rust-toolchain.toml` | |
| window + input | **winit** | pure Rust, X11 + Wayland + Win32 + Cocoa, physical key codes (the console key "left of 1" is `KeyCode::Backquote`), IME/text input for the console and chat |
| rendering | **wgpu**: upload the 8-bit frame plus a 256-colour palette, look the colour up in a fragment shader; integer or aspect-correct scaling; **softbuffer** fallback for machines without a usable GPU | the game draws an indexed 800x600 / 640x480 buffer, so the GPU only scales and converts. Palette effects stay exact |
| audio | **cpal** output, our own mixer (ported from `rl-emu/src/audio.rs`) | WASAPI / CoreAudio / ALSA (PipeWire and Pulse through their ALSA plugins). No system SDL needed for sound, which was a recurring problem in `rl-emu` |
| movies | own Cinepak + MS ADPCM AVI decoder (from `rl-emu/src/video.rs`) into `rl-media` | already written and tested; no ffmpeg |
| net | `std::net`, the TCP star + UDP discovery + UPnP from `rl-emu` (`rl-net`) | already fixes the slow DirectPlay; later a rendezvous/relay server for play without port forwarding |
| why not SDL | SDL2/SDL3 would work, but it brings a C build or system library on every OS and the audio-backend trap seen on Linux. winit/wgpu/cpal covers everything the game needs. If a hard blocker appears (gamepads, odd IME), `rl-platform` is a narrow interface and an SDL3 backend can be added behind it | |
| emulator during P0-P4 | keep Unicorn (`unicorn-engine` 2.1) | proven in `rl-emu` |
| memory model | game state stays at its guest addresses until P6. Rust reads it through typed views (`view!` macro). Memory comes from Unicorn while emulating and from a flat `Vec<u8>` after P5 | difftests and lockstep replay compare byte for byte; save games keep their format |
| original behaviour | exact by default, including original bugs that affect game rules. Fixes that change rules are opt-in through a rules profile (`FIXES.md`), and every multiplayer peer must use the same profile | multiplayer is lockstep, so peers must compute identical results |
| license | MIT (same as `rising-lands-re`) | |

## Risks and how the plan handles them

| risk | handling |
|---|---|
| Ghidra function boundaries are wrong or missed (the v0 CSV shows suspicious gaps, for example 5.8 KB after the 9-line stub `0x47fc54` and 4.9 KB after `0x48134c`) | P2-02 exact export plus a coverage audit of every `.text` byte not inside a function |
| Watcom register ABI varies per function (`#pragma aux`) | P2-02 derives inputs and outputs per function from register liveness. The difftest compares **all** registers on return, so a wrong ABI fails loudly |
| x87 floating point (80-bit intermediates; research progress is a double) | only 7 game functions show FP in the v0 scan. Port them with `f64`, difftest them, and fall back to an 80-bit soft-float helper where bits differ |
| hook overhead: a hot native leaf called from emulated code can be slower than the original | `RL_LOG_SLOW` frame budget; port hot call clusters together; it disappears in P5 |
| indirect calls (window procedure, AI script dispatch table `0x51a720`, callbacks) | the P2-02 export records indirect targets; a native caller dispatches through `Ctx::call(addr)`, which resolves to the native registry |
| divergence that is hard to find | `RL_NATIVE=` turns native functions on and off for bisection; lockstep replay reports the first divergent tick and the bytes that differ |
| legal exposure of a public repo | `ASSETS_AND_LEGAL.md`: no exe, data, decompiler output, disassembly listings or memory fixtures in git; CI checks for them |

## Effort and agents

* About 75 batches before P6. A P3 batch is ~1,200 decompiled lines, or one giant function. That
  fits one agent session.
* Mechanical leaf batches and CRT equivalents suit a fast model (Sonnet). AI, pathfinding, the unit state
  machine, the giant functions and the P2 infrastructure need Opus.
* Batches in the same wave are independent. Run several in parallel worktrees: they touch different rows
  of the CSV and different Rust files.
* What an agent needs to read is kept small on purpose: `AGENTS.md`, `docs/PORTING_GUIDE.md`, its batch
  file, and the `rl-tool slice` output for its functions. It does not need the whole decompilation.

## What the player gets along the way

* After P1: a build with no SDL or system audio library, the same fixes as `rl-emu`, and better scaling
  and HiDPI.
* During P3: nothing visible, by design. The behaviour stays identical.
* After P5: no C toolchain (Unicorn gone), a smaller binary, and a possible web build (wgpu + cpal run on
  wasm).
* P6: the rule fixes and features in `FIXES.md` §Candidates, mods, translation review, multiplayer
  without port forwarding.
