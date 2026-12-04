# P3-Gnn: giant function <addr> (template)

Copy this file for each function above ~1,000 decompiled lines (list in `docs/PLAN_DETAILS.md` §P3 ordering).

* status: open
* claimed by:
* depends on: every callee ported (check with `plan_batches.py`), or P2-01 nested calls
* model: opus

## Approach
1. `rl-tool slice <addr> --asm-only` and map the structure: switch tables, the cases and their sizes, shared
   tails. Write that map into this file first (that alone is a useful result if the session runs out).
2. Port case by case into a module (`rl-game/src/<subsystem>/<name>/case_XX.rs`) with a top-level `match`.
3. Difftest with fixtures filtered per case (`rl-tool difftest <addr> --where eax=0x17`) so a failure
   points to one case.
4. If the function is too big for one session, split the batch by case ranges (`P3-Gnn-a`, `-b`). The
   function only gets its `#[port]` registration when every case is done; until then, test the cases
   through the difftest harness only.

## Result
