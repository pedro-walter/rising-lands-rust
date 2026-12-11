# P4 plan: host cut-over (2026-12-09)

Progress (2026-12-11): P4-01 to P4-10 done; P4-11 is next, on the owner's go-ahead.

Goal (`docs/PLAN.md`): ported code calls Rust services directly and the main loop is native. Exit: no
import stub is reached in the scenario runs. Batches: `batches/P4-01.md` .. `P4-11.md`.

## Decisions (owner, 2026-12-09)

The owner accepted the proposed answers: Q1 (a) stackful coroutine; Q2 the original's frame and pacing;
Q3 existing recordings stay valid through P4 (so the native start-up reproduces the hashed `.data`
writes exactly), the exe's data sections stay loaded until P5 decides; Q5 port `P3-CRT-cold` in P4-10
with the synthetic difftest; Q7 one agent at a time, no worktrees, one batch, then wait for the owner.
Q4 and Q6 had no proposal; defaults until the owner says otherwise: multiplayer rows checked only by X1
stay `ported` (multiplayer untested until a two-peer run); the audio hash is a local check, not
committed to `.hashes`.

## Questions for the owner (as drafted; answered above)

1. **How native code yields.** The yield group (message pump, `GetAsyncKeyState` busy loops: 6 `todo` rows)
   must stop for host event processing in mid-function. Options: (a) stackful coroutine on the host
   thread (one more crate, e.g. `corosensei`; deterministic; busy loops keep the original's shape);
   (b) game code on its own thread, blocked at each yield point (no new crate, thread hand-off per step);
   (c) rewrite each busy loop as a state machine (no runtime support, code no longer mirrors the exe).
   Proposed: (a). P4-05 depends on this answer.
2. **Who owns timing.** Proposed: keep the original's frame (ends at an empty `PeekMessageA` poll) and
   its own `GetTickCount` pacing; the host runs "until the next frame end" per tick, the virtual clock
   in lockstep, the wall clock in play, as now. The alternative, `rl-platform`'s fixed tick driving one
   game frame per tick, changes pacing (player-visible) and invalidates the recordings.
3. **Recordings and the native start-up.** Proposed: yield points fall exactly where the stub path put
   them, so the existing `.rec`/`.hashes` stay valid through P4 (no re-record). For P4-09: must the native
   entry reproduce the Watcom start-up's writes to `.data` bit for bit (the state hash covers them), or may
   crt-owned ranges leave the hash? And when does the exe stop being needed: P4 stops running its code,
   but its data sections are still loaded until P5. Is a converted tables file from the player's exe the
   P5 target, or keep reading `RISING.EXE`?
4. **DirectPlay without a LAN (X1).** Proposed: unit tests on a fake network plus single-process
   scenarios driven by injected messages (P4-04). Do multiplayer rows verified that way count as
   `verified`, or stay `ported` until a two-peer run (loopback `mp-2p-lan`, or a real LAN)?
5. **`P3-CRT-cold` (41 rows, 6 KB).** Proposed: port in P4-10 with a new synthetic difftest (generated
   inputs, guest vs native on one snapshot), which also verifies the 31 `ported` crt rows no scenario
   runs. Alternatives: scenarios that reach them (hard: no game path found), or leave them to P5.
6. **Audio check.** The state hash skips sound buffers. Add an optional headless mixer hash for the
   DirectSound cut-over (P4-03), and commit it to `.hashes` or keep it a local check?
7. **Parallel agents.** Single agent now (owner, 2026-12-07). P4-05 and P4-10 could run beside the
   P4-02..04 chain in worktrees; allow it?

## Batch order

| id | scope | depends on | model | verification |
|---|---|---|---|---|
| P4-01 (done) | stub census tool; Win32 thunk/slot calls in ported code to `ctx.host().win32` | | sonnet | census, difftest, replays |
| P4-02 (done) | DirectDraw host service; `0x43ee21` | P4-01 | opus | difftest (`draw_frame` passes), replays + screen hash, census |
| P4-03 (done) | DirectSound host service; audio hash | P4-02 | opus | difftest (`shut_down` passes), replays, audio hash |
| P4-04 (done) | DirectPlay object host service; `0x46c9d3`; X1 injection | P4-03 | opus | unit tests, X1 scenarios, census; LAN untested |
| P4-05 (done) | resumable native ports (yield points); pilot `0x47c82c` | P4-01, Q1, Q2 | opus | replays with old recordings, `--native none --twice`, yield check |
| P4-06 (done) | giant `0x429278` (G03) | P4-05 | opus | difftest (non-yielding), replays, ESP trace |
| P4-07 (done) | `0x42c868` game tick, `0x42c3e4`, `0x43ed0e` | P4-05, P4-04 | opus | difftest, replays, ESP trace, yield check |
| P4-07a..e (done) | the AI script's 191 functions (P4-AUDIT) | P4-07, in order | sonnet (a, b, d), opus (c, e) | difftest, replays, new scenarios for the 51 no scenario runs |
| P4-08 (done) | native WinMain `0x460170` + `0x47500e`, pump service, shutdown scenario | P4-06, P4-07 | opus | replays, no guest game code runs, census, hand play |
| P4-09 | native entry point; 83 `P4-CRT` rows | P4-08, Q3 | opus | frame-0 state hash, zero guest instructions |
| P4-10 (done) | 41 `P3-CRT-cold` rows + 30 unverified crt rows | P4-01, Q5 | opus | synthetic difftest |
| P4-11 | exit check; write P5 batches | all | sonnet | zero stubs, zero guest code |

Parallel (if Q7 allows): after P4-01, the chain P4-02 → 03 → 04 (shared files: `com.rs`, `Services`),
P4-05 → 06, and P4-10 are independent. P4-07 joins the first two chains.

P4-AUDIT (2026-12-10) added P4-07a..e: P2-02 had retired the functions that only the AI script
(`RISING.RUL`) calls.

## Risks

* Coroutine stacks and Unicorn: `emu_run` inside a coroutine (Unicorn's `setjmp` state, stack size);
  support on Windows, macOS and ARM (watch GitHub CI after P4-05).
* Step boundaries drifting by one in a busy loop: every replay would diverge; `--bisect` and the ESP trace
  find it.
* G03 (12 KB) may need two sessions (`P4-06-a/-b`).
* DirectSound position polling (`GetStatus`, `GetCurrentPosition`) is the one host value not recorded;
  a windowed recording could differ (`docs/HYBRID.md` §6).
* Start-up writes the hash sees (P4-09); multiplayer stays untested without a LAN.
