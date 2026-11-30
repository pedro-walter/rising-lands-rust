# P3-CRT-heap: guest malloc, realloc and their helpers

* status: claimed
* claimed by: opus agent (single agent, worktree batch/P3-CRT-heap)
* depends on: P3-CRT, P3-012 (context: its stream and handle ports call malloc/realloc)
* model: opus

## Read
`docs/PORTING_GUIDE.md`, `batches/P3-CRT.md` and `batches/P3-012.md` (Results). `rl-tool slice` of the
functions below.

## Scope
The Watcom near heap: `malloc` 0x48e694 and `realloc` 0x49138d, with every helper they reach:
`0x490042` (allocate in one miniheap), `0x49054b` (grow the heap), `0x4904bb` (new miniheap,
VirtualAlloc), `0x490447` (link a miniheap), `0x49055c` (grow size), `0x4905a6` (out-of-memory hook),
`0x491b23`, `0x491b8f`, `0x491b31` (release empty miniheaps, VirtualFree), `0x48d7f4` (`free`),
`0x4900ea` (free in one miniheap), `0x491ffb` (`_msize`), `0x492004` (`_expand`), `0x49203e` (expand
in place). Code in `crates/rl-game/src/crt/heap.rs`. Block placement and heap memory must match byte
for byte (lockstep hashes the heap).

## Result
