# P3-CRT-stdio: stream buffers, read/write, getc and the printf engine

* status: done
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
33 functions: `crt/stdio.rs` (buffers, read/write, fflush, fgetc/fputc), `crt/printf.rs` (the format
engine and its helpers), `crt/console.rs` (getch/putch), `crt::string::itoa` 0x48c38b. Replay all: 8/8 identical.

* verified (difftest 100%, scenario-run): 0x48ebf6, 0x48ea5d, 0x48ec6d read, 0x48eda2 fill_buffer, 0x491298,
  0x48ea98 fflush, 0x48ee4e write, 0x48fd95, 0x48ecd5 fgetc, 0x48ed73, 0x48efe8 format, 0x48f2c2, 0x48f400,
  0x48f600 convert, 0x48f45f, 0x48c38b itoa.
* ported, unverified (no scenario reaches them; unit-tested): 0x48eee8 fputc (no text-mode stream write),
  %p/%ls/%hf/%X helpers 0x48f4a6, 0x48f483, 0x48f504, 0x48fae9, 0x49137f, the printf utoa/itoa copies 0x49131a,
  0x491364, the console (0x4912d3, 0x491f23, 0x491cda, 0x491ce5, 0x491c71, 0x491e18, 0x491c45, 0x491f99: file 0
  only, never read), 0x48f5f9 (the float hook).
* Not ported: the x87 float formatter behind the hook 0x4993cc (0x490254 and ~40 callees, set by the start-up
  routine 0x48e564). No format string in the exe or the INI texts uses %e/%f/%g; 0x48f5f9 calls it as guest code.
* Host: `Win32::read_file`, `write_file` and the four console calls (no console: succeed, write nothing); the
  `ReadFile`/`WriteFile`/console shims now go through them. `Ctx::host_bytes` reads an import's input.
* Fixtures v3: each host call records what the import wrote (`HostCall::wrote`, collected by the machine's
  `wr32`/`wr_bytes` during the import); `Recorded` answers `ReadFile` from it. Without it a buffer the call had
  touched before (a fresh `malloc` block) could not be replayed. Recapture with `--force` to get v3 files.
* Inventory abi is wrong for 0x48efe8 (eax dest, edx fmt, ebx &ap, ecx put callback) and 0x491298 (mask in EAX).
