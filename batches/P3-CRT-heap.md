# P3-CRT-heap: guest malloc, realloc and their helpers

* status: done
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
16 functions in `crt/heap.rs` (the Watcom near heap; all of them heap code). Replay all: 8/8 identical.

* verified (difftest 100%, scenario-run): malloc 0x48e694 (64/64), realloc 0x49138d (40/40), free 0x48d7f4,
  0x490042 mem_alloc, 0x4900ea mem_free (64/64 each), 0x49054b grow, 0x4904bb new_miniheap, 0x490447 link,
  0x49055c grow_size, 0x491b23 release_empty (16/16 each), 0x491ffb msize, 0x492004 _expand, 0x49203e
  expand_in_place (32/32 each).
* ported, unverified: 0x4905a6 (out-of-memory hook, always 0), 0x491b8f and 0x491b31 (release a whole
  miniheap, VirtualFree): no scenario reaches them; covered by unit tests.
* Host: `Win32::virtual_alloc(heap, size)` (the difftest answers the recorded address; the port clears
  `Heap::block_size(size)` bytes as the shim does), `Heap::virtual_free`. `io::getcwd` and `io::alloc_fd`
  now call `heap::malloc` / `heap::realloc` directly.
* Layout and globals (11 new, `0x4990bc`.. and `0x52223c`..): see the module doc. `0x49203e` takes the
  pointer's segment in EAX (always DS from its one caller); the port ignores it.
* Unblocked P3-012 rows, now difftest 100% and marked verified: getcwd 0x48c481 (24/24), sopen 0x48d00f,
  alloc_fd 0x48fb46, 0x48e7cd (64/64 each).
* P3-012 stream ports still fail only on calls into other unported CRT code, not the heap: fread 0x48c97b
  61/64 (0x48ebf6, 0x48ec6d, 0x48eda2), fwrite 0x48cb7a 20/48 (0x48ee4e, 0x48ea98, 0x48ebf6), fgets
  0x48ce96 0/64 (getc 0x48ecd5), sprintf 0x48cfbb 0/64 (format engine 0x48efe8). Left `ported`.
