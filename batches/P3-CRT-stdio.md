# P3-CRT-stdio: stream buffers, read/write, getc and the printf engine

* status: claimed
* claimed by: opus agent (single agent, worktree batch/P3-CRT-stdio)
* depends on: P3-CRT-heap, P3-012
* model: opus

## Read
`docs/PORTING_GUIDE.md`, `batches/P3-012.md` and `batches/P3-CRT-heap.md` (Results). `rl-tool slice` of the
functions below.

## Scope
Every unported CRT routine that P3-012's `fread` 0x48c97b, `fwrite` 0x48cb7a, `fgets` 0x48ce96 and `sprintf`
0x48cfbb reach: 0x48ebf6 0x48ea5d 0x48ec6d 0x48eda2 0x491298 0x48ea98 0x48ee4e 0x48fd95 0x4912d3 0x491f23
0x491cda 0x491c71 0x491e18 0x491c45 0x491f99 0x491ce5 0x48eee8 0x48ecd5 0x48ed73 0x48efe8 0x48f2c2 0x48f400
0x48f600 0x48c38b 0x48f45f 0x48f483 0x48f4a6 0x48f504 0x48f5f9 0x48fae9 0x49137f 0x49131a 0x491364.
The format engine must match Watcom's output byte for byte. Code in `crates/rl-game/src/crt/`.

## Result
