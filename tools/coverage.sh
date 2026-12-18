#!/usr/bin/env bash
# Line coverage per file (llvm-cov), filtered to paths relative to crates/ (prefix match).
#   tools/coverage.sh [--no-run] [PATH ...]     e.g. tools/coverage.sh rl-game/src/crt
# --no-run reuses target/coverage/cov.json from the last run. A full run takes ~10 minutes.
set -euo pipefail
cd "$(dirname "$0")/.."
json=target/coverage/cov.json
if [ "${1:-}" = "--no-run" ]; then
  shift
else
  mkdir -p target/coverage
  timeout 1500 nice -n 19 ionice -c 3 taskset -c 0-5,8-13 \
    cargo llvm-cov --locked --workspace -j 12 --json --summary-only --output-path "$json" >&2
  nice -n 19 cargo llvm-cov report --locked --lcov --output-path target/coverage/lcov.info >&2
fi
python3 -I tools/coverage.py "$json" "$@"
