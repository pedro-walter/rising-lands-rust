# The oracle: what the original exe gave us, and how to get it back

Everything the port is checked against was made by the original `RISING.EXE` running in the emulator, which
P5-09 removed. No new answer of the original can be had without getting the emulator back, so this page says
what exists and how to do that. Written in P5-01 (2026-12-11), updated in P5-09.

## What there is

1. **Recordings in git**: `scenarios/*.rec` and `*.hashes` (57 scenarios, listed in `scenarios/BASELINES`; those of P5-10 and P6-01 were
   recorded from an `emu-final` checkout): inputs and per-frame state and screen
   hashes of the original. `rl-tool replay all` compares the port to them. Valid as long as memory stays at
   the original's layout (until P6 moves a subsystem). `scenarios/*.audio` (P6-11) is the sound, tick by tick,
   compared by `replay`, `validate` and the queue; 48 of them are the original's code's (ports off, on the port's
   mixer; `batches/P6-11.md`), the rest the ports' at `p6-base`. Sound does not depend on the memory layout.
2. **Fixtures** (local, never committed, derived from the exe): `local/fixtures`, one directory per function
   address, up to 64 recorded calls each (`rl-tool difftest`). 1151 directories (828 at the start of P5-01, 323 added
   by P5-01's extra capture), 39,852 files, 9.8 GB. Other local capture directories `local/fixtures-*` hold
   174 more functions' fixtures that were never merged.
3. **Archive**: `local/oracle-archive/` (gitignored, inside the repo; decision D6): one `NAME.tar.zst` per function
   directory plus `MANIFEST.tsv` (commit, date, file count, sha256 of the tar stream and of the archive per
   directory). The first fixture set sits at the top level, every other set under `extra/<set>/` (the
   `local/fixtures-*` directories and `fixtures-p501`, P5-01's capture). About 0.8 GB packed (9.8 GB of fixtures compress well).
   **Owner (2026-12-18): keep it indefinitely, unless it becomes fully obsolete; no reminders.**
4. **Tags**: `emu-pre-p5` (P5-01: the whole emulator and its tools, always built), `emu-final` (P5-09: the last
   state with the emulator, behind `--features emu`).
5. **Frozen build** (P6-10): tag `p6-base`, and its release binaries in `local/oracle-archive/p6-base/` (below).
6. This page.

## The frozen build and the guard of the baselines (P6-10)

Every later P6 slice is compared with tag `p6-base`. `local/oracle-archive/p6-base/` of the main checkout holds its
`rising-lands` and `rl-tool` (Linux x86-64, read-only, never rebuilt over) and `MANIFEST` (commit, toolchain, sha256).
It answers what the original no longer can, as "what the ports did at `p6-base`", not as "what the original does".

```
P6=<main checkout>/local/oracle-archive/p6-base           # RL_INSTALL and RL_DISC set, run from the repo root
(cd $P6 && sha256sum -c <(sed '1,/^sha256:/d' MANIFEST))  # the binaries are the frozen ones
$P6/rl-tool replay --work local/replay-p6 all             # rl-tool runs the rising-lands beside it
$P6/rl-tool record --work local/replay-p6 NAME            # a new baseline from scenarios/NAME.script
python3 -I tools/baselines.py --add --origin ports        # list it in scenarios/BASELINES
```

To compare two builds beyond the committed hashes, run the same scenario with both (`--work` apart) and compare what they
leave there (`audio-hash`, `mp-compare`, screen dumps). The frozen `rl-tool` knows only what existed at `p6-base`: a script
with a newer debug command needs a newer build. If the binaries are lost, `git worktree add <dir> p6-base` and
`cargo build --release --locked --workspace` there give the same behaviour (not the same bytes).

**Guard** (`tools/baselines.py`, step "baselines" of `ci-local.sh` and `ci.yml`). It fails when a file of
`scenarios/BASELINES` is changed or gone, when a `.rec`/`.hashes`/`.audio`/`.pixels`/`.saves` under `scenarios/` is not listed, and when a baseline
differs from what git holds at `p6-base`, or at the merge base with `origin/master` (on master itself: HEAD and HEAD^1; in
CI also the commit before the push), even if its line in the list was changed with it. A baseline added after `p6-base`
may be recorded again only on the branch that adds it. Without the tag or the history (a shallow clone) it fails with
"cannot check": `git fetch origin tag p6-base`, or `fetch-depth: 0`. A new kind of baseline file must be added to
`SUFFIXES` in the script. A change the owner approves to a baseline means changing the guard in the same commit, in
the open: there is no switch.
`RERECORDED` in the script lists, by hash, the `fixed` recordings the owner let be made again (2026-12-23: `m01-store-fixed`, `m24-waves-fixed`);
it does not work for a recording of the original.

## Checks that do not depend on addresses (P6-12)

The two columns of a `.hashes` file both depend on where things lie in guest memory: the state hash covers addresses, and
the screen hash is keyed by the primary surface's address. Two further baselines do not, and stay comparable when P6 moves
the memory. Both are recorded from the ports (the build of P6-12, whose game code is that of `p6-base`), so they show
"unchanged", not "as the original".

* `NAME.pixels` (`rl_hybrid::pixels`, `RL_PIXEL_HASHES`): size, pixels and palette colours of the primary surface at the end
  of every frame, before any scaling or presentation, chained from frame 1; one line each 100 frames and one at the end. A
  difference is named as a range of frames. To find the frame, run both builds with `RL_PIXEL_BLOCK=1` and compare the
  `run0.pixels` in their work directories (`RL_SCREEN_DUMP` then gives the pictures).
* `NAME.saves` (`rl-tool`, `observe.rs`): hash, size and name of every file a run leaves in its user directory (directories
  starting with a dot are the host's own). A scenario without this file must write none. Only what is there at the end is
  seen: a file a scenario writes twice counts once.

One thing is left out of a save's hash: the save's name is 32 bytes written from a stack buffer, and what follows its NUL
is stack residue (code addresses among it), which no load reads. It counts as zeros.

**Saves hold no heap addresses** (checked in P6-12 on saves of missions 1, 2, 3, 4, 5 and 22): a build with the guest heap
moved by 0x123450, the stack pre-filled with 0xa5 and the first ESP 0x40 lower wrote the same bytes as the normal build,
while its state hashes differed from frame 1.

`replay`, `validate` and `tools/rlq.sh run validate` run both checks; `record` writes both files for a new scenario.

## Which subsystem differs (P6-13)

`crates/rl-game/src/digest/table.rs` cuts the hashed state into named fields, each with an owner: the subsystems of part C of
`docs/P6_PLAN.md`, then groups that part C does not move (session, interface, network, graphics, text, files, shell, runtime,
constants). A digest is made of the bytes with every address replaced by the field it points into and the offset there, so it does
not change when the state moves, and an owned struct can give the same one (`rl_game::digest::Source`).

```
rl-tool digest NAME...              # where this build leaves NAME.hashes; then dumps of that frame from the frozen build and
                                    # this one, compared: owner, field, record and offset (--base BIN or RL_BASE_BIN: another game)
rl-tool digest --frames NAME...     # both games write RL_DIGEST (a digest per owner and frame), for when the state hash cannot
                                    # compare because the state lies elsewhere; BIN not older than P6-13
rl-tool digest --diff A B           # two state dumps, or two digest files
rl-tool digest --cover DUMP...      # what each owner holds, what no field claims, addresses without a stand-in
```

No digests are committed: they follow from the state, so while the `.hashes` hold they add nothing, and any later build can make them
from the recordings as long as it still matches those. They change when the table does. Record them, if at all, just before
the shadow memory goes (P6-35).

## State that has moved into structs (P6-15)

The state hashes stay valid while the state moves: a struct writes itself back to the original's addresses before a hash, a dump, a
console command or a network check (`docs/BRIDGE.md`). `validate` and `replay --twice` run every scenario once as it is played and once
with `RL_BRIDGE_CHECK=1`, which stops at a byte left out or at a use of an old address; both are compared with the same baselines.

The fixtures go on as they are: the difftest fills the structs from the read set and counts their changes as writes. Those that cannot check a port any more are
listed in `inventory/retired_fixtures.csv` with the unit test that does it instead (none so far, 2026-12-23).

## Make and check the archive

```
tools/oracle-archive.sh                         # packs local/fixtures into local/oracle-archive
tools/oracle-archive.sh --src local/fixtures-X --out local/oracle-archive/extra/fixtures-X
tools/oracle-archive.sh --verify                # decompresses everything and compares with the manifests
```

Unpack one function: `tar --zstd -xf local/oracle-archive/0x4xxxxx.tar.zst -C DIR`. The pack never modifies its
source. `--verify` reads every archive back (archive sha256, sha256 of the decompressed tar stream, file count).

## Rebuild the oracle (any time later)

Use a separate checkout, so that the current one stays as it is:

```
git worktree add ../rl-emu-final emu-final
cd ../rl-emu-final
export RL_INSTALL=<the INSTALHD folder> RL_DISC=<the extracted disc root>
cargo build --release --workspace --features emu   # needs cmake and a C compiler
target/release/rl-tool capture --scenario all -n 16 --out local/fixtures-new ADDR...   # all addresses in ONE call
target/release/rl-tool difftest --dir local/fixtures-new ADDR...
target/release/rl-tool difftest --synthetic N --seed S all                              # crt rows with a generator
target/release/rl-tool replay --native none --twice all                                 # original beside the recordings
```

Rules: give every address in one `capture` call and write to a separate `--out` (a one-address capture into a
directory wipes it); copy into `local/fixtures` only after the difftest passes. Needs the local exe and disc.

## Thin spots (2026-12-11, after P5-01)

Ported or verified rows (1457). A "call" is one recorded fixture call; fixtures counted over `local/fixtures`
and the other `local/fixtures-*` sets.

| rows | state |
|---|---|
| 890 | 8 or more fixture calls |
| 407 | game, 1 to 7 calls: every scenario reaches them, but they are called so rarely that the 48 scenarios give no more |
| 71 | crt, 0 calls, a synthetic generator (`rl-tool difftest --synthetic`) covers them |
| 54 | crt, 0 calls, no generator (the cold C runtime the start-up and shutdown run; checked only by the replays) |
| 20 | crt, 1 to 7 calls, no generator |
| 9 | game, 0 calls, never reached by a scenario: `0x40f645` `0x458088` `0x4580d4` and six in `0x47cd08..0x47cebe` (video switch, movies, Korean/Japanese glyphs) |
| 6 | game, 0 calls, reached but cannot be captured: `0x460170` (window main), four multiplayer enumeration callbacks (`0x46d430` `0x46d49c` `0x46d4df` `0x46d55c`), `0x47c82c` (movie play, resumable) |

Before P5-01, `local/fixtures` alone had 535 rows at 8+ calls; 485 game rows reached by scenarios had none (their
fixtures sat in side sets or were never captured). P5-01 captured all that were missing: 330 addresses in one
call, 16 calls each: 324 produced fixtures and all of them pass `rl-tool difftest`.

The 54 crt rows with no generator (addresses): 
`0x48d3c8 0x48d5ce 0x48d7f4 0x48d933 0x48d93a 0x48d942 0x48db89 0x48e327 0x48e517 0x48e53e 0x48e634 0x48e694 0x48e788
0x48e7ad 0x48e7c7 0x48e7cd 0x48e7d2 0x48ea5d 0x48ea98 0x48eb82 0x48ebf6 0x48ec6d 0x48ecd5 0x48ed73 0x48eda2 0x48ee4e
0x48efab 0x48f2c2 0x48f400 0x48f45f 0x48f600 0x48fb01 0x48fb46 0x48fc5b 0x48fcf9 0x48fd25 0x48fd54 0x48fd95 0x48fdea
0x48fdff 0x48fee7 0x48ff4a 0x490042 0x4900ea 0x490447 0x49054b 0x49055c 0x491298 0x49138d 0x491457 0x491b23 0x491ffb
0x492004 0x49203e`. A generator for them is the way to thin these out, while the emulator exists.

## Synthetic runs and the ports-off check

* `rl-tool difftest --synthetic 1000000 --seed S -j 12 all`, seeds 1, 2, 3 (71 crt rows with a generator; about 22 minutes
  a seed on 12 threads). 69 rows pass every call. Only `0x4925ba` and `0x4925ff` fail, by 1 ulp in the low bits of the
  result (seed 1: 32 and 30 calls in 1,000,000; seed 2: 26 and 24; seed 3: 23 and 24): the known failure of the
  emulator's host libm (`docs/HANDOFF.md`), the port is right. Left failing on purpose. Two rows (`0x48f5f9`,
  `0x490254`) have about 0.5% of calls that hang in the original (not compared), and six rows have original faults (not
  compared), identical in all three seeds.
* `rl-tool replay --native none --twice all`, the last time the original runs beside the recordings: 48 scenarios,
  2 runs each, all 96 identical to their `.hashes`; 5 min 27 s on 12 threads.

## What the current tree cannot do

No new fixtures, synthetic calls, ports-off runs, guest coverage or stub census (`docs/P5_PLAN.md`). A change
to a port is checked by `rl-tool validate all`: the difftest of the local fixtures and every replay, twice,
against the committed hashes, state, screen and audio. `rl-tool record` writes a new scenario from what the ports
do, and refuses to write over an existing `.rec`, `.hashes` or `.audio`.

## Baselines of the `fixed` profile (P6-14)

A recording with `rules fixed` in its header replays only with `RL_RULES=fixed`, and one without only with the
original rules. The original cannot answer for these and neither can the frozen build (it refuses them), so they
show only that the ports' `fixed` behaviour has not changed; `tools/baselines.py` gives them the origin `fixed`.
