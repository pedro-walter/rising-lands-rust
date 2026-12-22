#!/usr/bin/env bash
# Line coverage per file (llvm-cov), filtered to paths relative to crates/ (prefix match).
#   tools/coverage.sh [--no-run | -p CRATE] [PATH ...]     e.g. tools/coverage.sh -p rl-game rl-game/src/crt
# -p CRATE builds and runs the tests of that crate only (about a minute; its files' figures are its own tests' only).
# --no-run reuses target/coverage/cov.json from the last run. A full run takes ~10 minutes.
set -euo pipefail
cd "$(dirname "$0")/.."
json=target/coverage/cov.json
what=(--workspace)
if [ "${1:-}" = "-p" ]; then
  what=(-p "${2:?-p needs a crate}")
  shift 2
fi
if [ "${1:-}" = "--no-run" ]; then
  shift
else
  mkdir -p target/coverage
  timeout 1500 nice -n 19 ionice -c 3 taskset -c 0-5,8-13 \
    cargo llvm-cov --locked "${what[@]}" -j "${COV_JOBS:-12}" --json --summary-only --output-path "$json" >&2
  nice -n 19 cargo llvm-cov report --locked --lcov --output-path target/coverage/lcov.info >&2
fi
python3 -I tools/coverage.py "$json" "$@"
