# P4-AUDIT: wrongly retired functions

* status: done
* claimed by: claude (opus 5.5), 2026-12-10
* depends on: P4-07
* model: opus

## Result

**Why P2-02 missed them.** The AI script executor `0x47d314` calls a function at `0x47d4ea` through its node record
(`0x514910`, 0x14 bytes each). `0x47e437` fills the nodes from `RISING.RUL`, which gives the functions by *name*;
`0x48d6fe` finds each address in `RISING.SBL` (the exe's symbol names, offsets from `0x401000`). No address of them is in
the exe, relocated or not, so a scan of the exe cannot find them. The site was in P2-02's list of unresolved calls.

**Fixed.** `tools/script_nodes.py` reads both files; `tools/inventory.py` counts the script's functions as targets of
`0x47d4ea` and stops if the files are missing. It now finds 646 unreachable functions (was 837, of both regions), the
same 191 fewer as the audit's own walk of the call graph.

| class | functions | bytes | lines | now |
|---|---|---|---|---|
| (a) reachable, run by a scenario | 140 | 13769 | 3563 | `todo`, P4-07a..e |
| (b) reachable, run by none | 51 | 5934 | 1494 | `todo`, P4-07a..e |
| (c) unreachable | 544 | 62220 | 14514 | `retired` |
| (d) fragment of a verified function | 24 | 330 | 193 | `retired` |

* (a) and (b): 134 script functions (the script names 136; 2 were verified already) and 57 that only they call.
* (b) includes `0x46030a`, named by a node no command leads to: kept as reachable.
* (c) includes 6 rows P2-02 called fragments; nothing reachable jumps to them (note corrected).
* The 169 game functions with emulated code in `coverage --native all` are: the 140; 12 of (b) and 12 other rows whose
  tail is shared with a function that ran (they were not entered); the main loop (`0x460170`, `0x47500e`); `0x402738` and
  `0x402c98` (dead; `m01-marks` calls them from the debug console); `0x41a4f4` (verified; its guest copy, which F03
  patches, is called by emulated steps only).
* With every port off (`coverage all`) no (c) row is entered in any scenario, but those two debug calls.
* Ported dispatchers that call these: only `run_list` (`0x47d314`), through `ctx.call`, which runs a port once there is
  one. No stored pointer leads to a retired row, so no other table does.
* None can yield: no imports, and their callees are native.

**Found on the way.** The one expected difftest failure, `0x4829c8`, is a port bug, not missing handlers (P4-07a).

**Not checked.** What other editions' `RISING.RUL` name: this is the PT-BR disc's.
