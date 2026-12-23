# Job queue (`tools/rlq.sh`)

Runs the slow checks in parts, on this machine first, then on LAN hosts, then on cloud spot VMs. Any number of agents
may submit at once: they share the machines instead of fighting over the CPU. `tools/rlq.sh --help` lists every command.

```bash
tools/rlq.sh run validate all          # the same checks as `rl-tool validate all` (build --release first)
tools/rlq.sh run validate m04-trade    # some scenarios; --no-difftest, --no-replay, --no-twice as in rl-tool
tools/rlq.sh run ci                    # the steps of tools/ci-local.sh; clippy and test at the same time
                                       # ("baselines" reads git history: run at submit, its result goes in the job)
tools/rlq.sh run src -- cargo test -p rl-game units::      # any command in a copy of the source tree
tools/rlq.sh run bin -e RL_HEADLESS=1 -- {bin}/rising-lands ...   # any command with the release binaries
tools/rlq.sh top                       # live view: each machine's slots, real load and parts; q quits
tools/rlq.sh status                    # jobs, what runs where, cloud cost so far
```

A command waits for its job and exits 0 only if every part passed. `--detach` returns at once; `wait JOB` picks it up
again. The files are copied when the job is submitted, so the tree may be edited and rebuilt while it runs. The queue's
service starts by itself with the first job, always from the main checkout's files, and ends after 15 idle minutes.

## What counts as a pass

* Exit code 0 **and** the expected output: each replay must report its scenario's exact number of identical frames, each
  difftest pack every port with every one of its fixtures. A part that did not run cannot pass.
* A part that fails on another machine runs once more here. If it fails here too, it is a failure; if it passes, the job
  **still fails** with `MACHINES DISAGREE`, since the same bytes gave two answers: look into it.
* A part whose machine went away (spot VM taken back, laptop asleep) runs again elsewhere; after five losses it fails.
* Everything sent is named by its sha256 and checked before it is unpacked.

## Where things run

* **Here:** up to `slots` CPUs, on the cores and at the priority of `docs/HANDOFF.md` (`nice 19`, `ionice` idle), less
  what other programs use, with 4 GB of memory left free. A job with little left to do
  goes before a large one (waiting makes up for size); inside a job the longest part starts first.
* **LAN hosts:** over ssh, at `nice 19`. They need x86-64 Linux, Python 3, zstd and rsync. The binaries come from here; a
  host with an older C library gets ours along with them (nothing is installed). A slow host gets only parts that it ends
  before everyone else would wait for it. Add one: `tools/rlq.sh host add SSH_NAME --slots N --mem GB`. Files are in
  `~/.cache/rlq` there. They run no `src` or `ci` parts (no toolchain).
* **Cloud:** VMs start when what waits is worth more than a minute of this machine, as many as finish it in about four
  minutes, within the quota and the budget. Each takes parts until it is idle for 5 minutes, then deletes itself; a hard
  limit ends it after 6 hours. They have no public IP and take their work from the bucket.

## Settings

`~/.config/rising-lands/queue.toml` (names of projects and hosts stay out of the repo), read again while running; the
defaults are at the top of `tools/rlq/rlq.py`. State, logs and copies: `local/queue/` of the main checkout, shared by all
worktrees.

```bash
tools/rlq.sh budget 25       # the most to spend, in BRL, since the last `budget reset`
tools/rlq.sh cloud on        # or off: starts no more VMs, the running ones get nothing new; `cloud stop`: off, and deletes them now
tools/rlq.sh cloud setup     # the bucket: public access blocked, objects deleted after 7 days
tools/rlq.sh cloud image     # the VMs' disk image: C tools, Rust, the crates. Again after Cargo.lock or the toolchain changes
```

The cost is the queue's own estimate (VM hours times the price in the settings, set a little high), not the bill. At the
limit no VM starts and the running ones are deleted. The image and the bucket cost a few cents a day more.
Without an image that matches `Cargo.lock` and `rust-toolchain.toml`, the cloud still runs replays and difftests, not `ci`.

Game files and fixtures are copied only to the hosts in the settings and to the private bucket (the owner agreed on
2026-12-22); the rules of `docs/ASSETS_AND_LEGAL.md` hold there as well.
