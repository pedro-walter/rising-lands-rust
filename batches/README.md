# Batches

One file per unit of work an agent can finish in one session. Phases and order are in `docs/PLAN.md`.

## Protocol

1. Pick the lowest-numbered batch with `status: open` whose `depends on` batches are all `done`.
   Batches in the same wave without a dependency between them can run in parallel (separate worktrees).
2. Claim it: set `status: claimed` and `claimed by:`, then commit and push that change alone, on branch
   `batch/<id>`.
3. Do the work. Read only what the batch lists under **Read**.
4. Fill in **Result** (a few lines for the next agent), set `status: review`, and open a PR. The PR merge
   sets `status: done`.

Statuses: `open`, `claimed`, `review`, `done`, `blocked` (say why in Result).

P3 batches are generated: `python3 -I tools/plan_batches.py next -n 3 --write` cuts the next ready
ones from `inventory/functions.csv`. Giant functions get hand-written `P3-G*` files.

## Index

| id | title | depends on | model |
|---|---|---|---|
| P0-01 | Workspace, CI, import rl-assets and rl-tool | | sonnet |
| P0-02 | Import rl-emu as rl-hybrid (+ rl-media, rl-net, rl-host split) | P0-01 | opus |
| P0-03 | Local RE environment (`tools/setup-re.sh`, Ghidra scripts) | P0-01 | sonnet |
| P1-01 | `rl-platform` API + headless backend | P0-02 | opus |
| P1-02 | winit + wgpu present (softbuffer fallback) | P1-01 | opus |
| P1-03 | cpal audio + mixer port | P1-01 | sonnet |
| P1-04 | Switch rl-hybrid to rl-platform, remove SDL2 | P1-02, P1-03 | opus |
| P2-01 | Spike: Watcom ABI glue and nested guest calls | P0-02 | opus |
| P2-02 | Exact inventory from Ghidra (bounds, xrefs, ABI, globals) | P0-03 | opus |
| P2-03 | `#[port]` macro, registry, `RL_NATIVE` | P2-01 | opus |
| P2-04 | `rl-mem`: Mem trait, Flat backend, `view!`, layout seed | P2-01 | opus |
| P2-05 | Capture + difftest | P2-03, P2-04 | opus |
| P2-06 | Lockstep replay, scenarios, coverage | P2-05, P1-01 | opus |
| P2-07 | Agent tooling (`slice`, name import) + first ported function + first P3 wave | P2-02, P2-05 | opus |
| P3-*  | generated porting batches | P2-07 | sonnet (leaves), opus (AI, pathfinding, giants) |
| P3-CRT | C runtime equivalents | P2-07 | sonnet |
| P4-* | host cut-over (written at the end of P3) | P3 | |
| P5-* | de-emulation (written at the end of P4) | P4 | |
