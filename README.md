# rising-lands-rust

A Rust reimplementation of **Rising Lands** (Microïds, 1998), built by porting the original program
function by function while it keeps running. It targets Linux, Windows and macOS on x86-64 and ARM64.

**No game data is included.** You need your own copy of the game disc (see [`docs/HOWTO.md`](docs/HOWTO.md)).

Status: bootstrapping (not playable yet). Start with [`docs/PLAN.md`](docs/PLAN.md). Contributors and agents: [`AGENTS.md`](AGENTS.md).

To build: Rust (rustup); on Linux also ALSA's headers (`libasound2-dev`). The Unicorn CPU emulator, a
development tool behind `--features emu`, needs a C compiler and CMake too. Details: [`docs/HOWTO.md`](docs/HOWTO.md).

| doc | what |
|---|---|
| [`docs/HOWTO.md`](docs/HOWTO.md) | getting the disc image, building, extracting |
| [`docs/PLAN.md`](docs/PLAN.md) | strategy and phases |
| [`docs/PLAN_DETAILS.md`](docs/PLAN_DETAILS.md) | decisions, risks, P3 ordering, effort |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | crates, the hybrid hook mechanism, memory model, determinism, platform layer |
| [`docs/PORTING_GUIDE.md`](docs/PORTING_GUIDE.md) | how to port one batch of functions |
| [`docs/FIXES.md`](docs/FIXES.md) | bug fixes and improvements to carry over, and candidates |
| [`docs/ASSETS_AND_LEGAL.md`](docs/ASSETS_AND_LEGAL.md) | data lookup, conversions, what may be committed |
| [`batches/`](batches/README.md) | work units and their order |
| [`inventory/`](inventory/README.md) | every function and known global of `RISING.EXE`, with porting status |
| [`docs/re/`](docs/re/) | reverse-engineering notes (AI, thief, objectives, formats, memory map) |

Based on rising-lands-re (asset decoders and the Unicorn-based emulator that ran the
original game). License: MIT. Rising Lands is the property of its rights holders.
