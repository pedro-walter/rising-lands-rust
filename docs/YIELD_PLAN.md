# Yielding paths in native code (P-YIELD)

Why: native Rust may call a guest function only if it cannot reach a yielding import (docs/HYBRID.md
section 2). The guest DirectPlay and message-pump code does reach one. This file is the plan and its
status. Mechanics are in docs/HYBRID.md; the checker is `tools/yield_check.py`.

## Decisions (owner, 2026-12-06)

1. Option (b): DirectPlay list-building moves into a host service (`rl_host::dplay`, `Services::dplay`).
   Native code gets the lists and calls the guest callbacks itself. F08 transport unchanged.
2. Inlined callbacks advance the lockstep step counter (`Services::skipped_steps`), so existing
   recordings stay valid. Callbacks + 1 steps per helper call, as the stub path took.
3. Receive paths are tested by replay only, single player, as already deferred (multiplayer deferred).
4. A development-only debug command to inject DirectPlay system messages: approved in principle, not
   built yet (see open items).

## Done

| phase | commit | what |
|---|---|---|
| A1 | 58446da | `yield_check.py`: DirectPlay vtable call sites are yield roots (`VTABLE_YIELDS`, later emptied) |
| A2 | e7c15b4 | acceptance test `native_enum_sessions_runs_the_guest_callback_without_yielding` (was ignored) |
| B1 | f6437b2 | `rl_host::dplay`: list-building as a host service, `Network` trait, tests |
| B2 | 7f07fe8 | `rl_game::multiplayer::dplay_calls` helper; `Services::dplay`, `skipped_steps` hook |
| B3 | 877bf89 | `0x46c9ac` ported as `multiplayer_enum_providers` (DirectPlayEnumerate through the helper) |
| B4 | 884d51a | `0x46ca5e` and `0x46cc70` use the helper; acceptance test enabled and passing |
| fix | 2e6eb3e | `yield_check.py` accepts `0x46c9ac` (guest imports column still lists `#2`) |

Verification at 2e6eb3e: workspace tests 760 passed / 0 failed / 5 ignored; `replay all` 25/25
identical; CI green. Multiplayer itself is not exercised: no fixtures, no LAN run.

## Still open

| item | functions | blocker / next step |
|---|---|---|
| C1 | `0x45ea7c` (P3-060 receive loop) | Done (P3-C12): ported as `multiplayer::commands::await_records`, yield check passes. No fixture (single player never calls it), stays `ported`. |
| C2 | `0x45edc0` (P3-060, 40 cases) | Done (P3-C12): ported as `multiplayer::commands::run_command`, difftest 64/64 (single player calls it too). |
| C3 | `0x4682bb` (screen dispatch, 858 lines) | Done: ported (P3-C3), yield check passes. C1/C2 are unblocked. |
| D1 | `0x460170`, window procedure of `0x46006c` (done: `0x47c82c` P4-05, `0x42c868` P4-07, as resumable ports, `docs/HYBRID.md` §7) | Message pumps / GetAsyncKeyState busy loops: yield by design. Port together with the native main loop (P4). Keep their step boundaries. Then drop `0x46006c` from `KNOWN_REACHES`. |
| D2 | `0x429278` (P3-G03, giant) | Done (P4-06): `input::handle`, resumable. |
| D3 | `0x42c3e4` (menu button, P3-055 revert) | Done (P4-07): `menu::choose`, a plain port: all its callees are native, the yield check passes. |
| D4 | `0x46c9d3` (#1 path, P3-007) | Done (P4-04): ported as `multiplayer::session::create_object`, verified. |
| X1 | debug command injecting DirectPlay system messages | Done (P4-04): `dp` (`docs/re/DEBUG.md`), scenarios `mp-lobby` and `mp-game`. |
| X2 | `0x417698` in `KNOWN_REACHES` | Done (3ef6634): dropped once `0x46c9ac` lost its guest `#2`. |

## Notes for whoever picks this up

- Group D is deferred to P4: those rows carry a batch tag (`P3-055`, `P3-060`, `P3-G03`, `P-YIELD-D1`), so
  `plan_batches.py next` never hands them out.

- Check a change with `python3 -I tools/yield_check.py inventory/functions.csv --check` (exit 1 on any
  reach not in `KNOWN_REACHES`). Vtable calls the walk cannot see go into `VTABLE_YIELDS`.
- Every phase needs `rl-tool replay all` (25/25) and `--native none --twice all` before a commit.
  Scenarios are single player only.
- Clobber list of `multiplayer_enum_providers` is `edx, eflags`, not the inventory's
  `eax edx ebx ecx`; the agent says EBX and ECX are saved and restored. This is not independently verified.
