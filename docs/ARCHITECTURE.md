# Architecture

## Crates

```
crates/
  rl-assets      decoders for the original formats (from rising-lands-re; CMP, PIE, LZS, ETA, INI, ...)
  rl-media       AVI (Cinepak video, MS ADPCM audio), WAV, raw CD audio tracks; resampling
  rl-platform    window, present, input, audio output, timing, headless backend (winit + wgpu/softbuffer + cpal)
  rl-net         TCP star session, UDP LAN discovery, UPnP (from rl-emu net.rs / upnp.rs), and the way through a relay
  rl-relay       the relay server (P6-50): joins two outgoing connections by a code and copies bytes; knows nothing
                 of the game. Its messages are `rl_net::relay`
  rl-host        what the game asked of Windows, as Rust services: VFS (C: install + per-user overlay,
                 D: disc, case-insensitive, TEXT_FIXES), INI reading, surfaces/palette, sound buffers,
                 MCI movies and CD music, the DirectPlay session model, the guest heap allocator
  rl-mem         `Mem` trait, the flat backend, `view!` macro for typed records, x86/x87 helpers
  rl-port-macros `#[port(...)]` proc-macro: registers a Rust fn as the replacement of a guest function
  rl-game        the ported game code, one module per subsystem (economy, research, units, buildings, ai,
                 monsters, objectives, pathfind, ui, net_commands, save, crt, ...)
  rl-hybrid      the flat machine that runs the ports (host state, lockstep, net sync, debug console)
  rising-lands   the binary: options, launch flags, debug console UI; its
                 frontend maps rl-platform input to host keys, prompts and the host-drawn pointer
  rl-tool        disc extraction, asset conversion, `slice` (per-function decomp/disasm for agents), difftest, replay
```

Dependencies point downwards: `rising-lands → rl-hybrid → rl-game → rl-host, rl-mem → rl-platform, rl-media,
rl-net, rl-assets`. The crate name `rl-hybrid` dates from the port, when an emulator ran the original code beside the ports
(P0 to P5-08; removed in P5-09, `docs/HYBRID.md`).

## How a ported function runs

* `#[port(0x4704dc, abi = "eax -> eax")]` on a Rust fn adds it to a link-time registry. At start
  `rl_hybrid::natives` installs every entry whose `check` value matches the player's exe.
* The flat machine (`rl-hybrid/src/flat.rs`) enters the exe's entry point, itself a port, on a coroutine.
  Ports call ports: `ctx.call(addr, args)` is a direct Rust call through the registry, and a call of an
  address that is no port stops the machine. There is no guest code.
* Watcom passed the first four arguments in EAX, EDX, EBX, ECX and the rest on the stack, the callee
  popping those, and returned in EAX (EDX:EAX for 64 bits, ST0 for floats). In this exe many callees leave
  their argument registers changed and a few return in ESI (`docs/HYBRID.md` §3), so the ABI is recorded
  per function in the `abi` string, which the difftest checks register by register.
* A port that polls for messages or keys is marked `resumable`: it can be suspended at a poll until the
  next step (`docs/HYBRID.md` §7). Plain ports cannot.
* Native code that needs an import, such as `ReadFile` in the ETA loader, calls the `rl-host` service
  directly. The import stubs are still laid out in guest memory, because the state hash covers the import
  slots and the original's pointers to them.
* Win32 imports are methods of `rl_host::win32::Win32` (`ctx.host().win32`, one method per import,
  the import's own arguments and return value). Its host implementation is `win32::Imports` over the
  VFS; message boxes and file reads come back as `Notices` that `rl-hybrid` turns into toasts and lockstep
  file records. Movies (`mciSendCommandA`) are there too (`win32::Movies`). A difftest answers the same trait from the original's recorded host calls.
* DirectDraw is `rl_host::ddraw::DirectDraw` (`ctx.host().ddraw`, one method per DirectDraw method) in
  the same way: `ddraw::Host` holds the surfaces and the palette. Its objects are still guest heap blocks with a vtable
  (`rl_host::com::Table`), because the heap is hashed. A method's results come back as values and the
  port writes them to guest memory. The fixtures record these calls under their stub's address; the
  difftest finds that in the vtable the original read.
* DirectSound is `rl_host::dsound::DirectSound` (`ctx.host().dsound`), the same over the mixer: samples
  in guest memory, plus the mixer's copy (`audio::Voice`). `loading`, its one method that is not
  DirectSound's, names the sound about to be loaded, for the volume options (F16). The services of one
  `Services` share the COM table and guest memory through `rl_host::com::Guest`. The state hash leaves
  sound buffers out, so `rl-tool audio-hash` (`RL_AUDIO_HASH`) checks what the mixer plays.
* DirectPlay is `rl_host::dplay::DirectPlay` (`ctx.host().dplay`), the same over a `Network`: `Net` (F08,
  `rl-net`) in normal play, `Offline` in every lockstep run (`RL_RECORD`, `RL_REPLAY`, `RL_HASHES`,
  `RL_LOCKSTEP`), which opens no socket. `Offline` hosts a session and lists it again once closed, so it
  can be joined. Sends to other players go nowhere; what is received comes from the `dp` debug command.

## Memory and typed views

```rust
// rl-game/src/layout/units.rs
pub const UNITS_PTR: Global<u32> = Global::new(0x4e19a0); // -> Unit records, slot 0 unused
view! {
    pub Unit @ *UNITS_PTR.addr, owned UnitRecord, stride 0x114, count 800 { // the structs have the records (docs/BRIDGE.md)
        owner: u8 @ 0x00, kind: u8 @ 0x01, state: u8 @ 0x02, tile: u16 @ 0x08,
        steal_target: u16 @ 0xc0, steal_kind: u8 @ 0xc4,
    }
}
let u = Unit::at(slot as u32);
if u.state(ctx) == 0x17 { u.set_state(ctx, 7); }
```

* `rl_mem::Mem` is the memory interface (`rd8/16/32`, `wr8/16/32`, `rd_bytes`, `wr_bytes`); `Ctx`,
  `rl_mem::Flat` and `rl-hybrid`'s host-allocated memory implement it. `view!` records (at a base or from an
  address), `Global<T>` and `Array<T>` work on any `Mem`.
* Each record layout and global is defined once in `rl-game/src/layout/`, mirroring
  `inventory/globals.csv`.
* Reads past the image end return zero. The original often indexes the building table with `0xffff`
  ("none"), and the emulator it was checked in mapped zero pages there.
* Width-exact arithmetic: u8/u16 wrap, `idiv` truncates toward zero, shifts follow x86 (`sar` vs `shr`).
  `rl-mem` provides helpers such as `x86::idiv32` (`None` where the CPU raises #DE) and `x86::sar16`. Division by zero in the original would
  crash, so the Rust version panics with the address in debug builds and logs in release.
* The guest heap stays a first-fit allocator inside the flat address space (`rl_host::heap`), because
  pointers to heap blocks are stored in game memory. Save files held none in the states P6-12 tried (`docs/ORACLE.md`).

## Guest memory

The flat machine maps `0x400000..0x1800000` plus the stack and the heap range, initialised from the sections
of the player's `RISING.EXE` (data only: none of its code runs). This is still the original memory layout,
so a P6 refactor can move one subsystem at a time into owned Rust structs, keeping the original save-game
(de)serializer.
What has moved is `rl_game::bridge::State` (the random seed so far): `docs/BRIDGE.md`.

## Determinism

Multiplayer is lockstep: peers exchange commands and every peer computes the same state. So:

* game code never reads host time, host randomness or host input directly. It gets them through `rl-host`,
  which the replay recorder logs;
* the game RNG (`0x497164` seed) is the only randomness;
* rule-changing fixes are part of a rules profile that the session handshake compares;
* lockstep replay (P2-06) is the test that all of this holds: the same recorded input must give the same
  state hash on every tick, on any OS or CPU, as the original gave.

A player's games can be recorded and played back too (P6-46, `rl-hybrid::recording`): the whole state where the game
begins, then per frame the input and what the host answered (`rl_host::tape`). A new field of `Core` or of the bridge's
`State` does not compile until `recording::state` or `State::apart` says what a recording does with it.

## Platform layer

```
rl-platform::run(App) — owns the event loop (winit), calls:
  app.tick(&Input) at the game's fixed rate (RL_FPS, 30 by default; game speed 1x/1.5x/2x)
  app.frame() -> Frame { pixels: &[u8], width, height, palette: &[[u8;3];256], cursor: Option<Sprite> }
  audio: a cpal stream pulls from the rl-host mixer (channels tagged music/hammer/effects/voices)
Headless backend: no window, no audio device, scripted input (RL_SCRIPT), PNG shots — used by tests,
captures and lockstep replay.
```

Present path: the frame uploads as an `R8Uint` texture and the palette as a 256x1 texture. A fragment
shader does the lookup and scales to the window (integer scale with letterbox, or fit). The softbuffer
fallback does the lookup on the CPU. Cursor: the game's own pointer sprite drawn by the host, as in
`rl-emu`.
