#!/usr/bin/env bash
# Runs the checks of .github/workflows/ci.yml on this machine, with the time each one took.
# Covers the Linux x86_64 jobs only: Windows, macOS and Linux ARM still need GitHub Actions.
# Coverage runs only with --coverage, which fails under 90% workspace line coverage (docs/UNIT_TESTS.md);
# in CI it is report-only.
#
#   tools/ci-local.sh [--coverage]
set -euo pipefail
cd "$(dirname "$0")/.."

coverage=0
for arg in "$@"; do
  case "$arg" in
    --coverage) coverage=1 ;;
    *) echo "usage: $0 [--coverage]" >&2; exit 2 ;;
  esac
done

summary=()
step() {
  local name=$1; shift
  echo "== $name"
  local start=$SECONDS
  "$@"
  summary+=("$(printf '%5ds  %s' $((SECONDS - start)) "$name")")
}

total=$SECONDS
step "no game data" tools/check-no-assets.sh
step "baselines" python3 -I tools/baselines.py
step "baseline guard tests" python3 -I tools/test_baselines.py
step "fmt" cargo fmt --all --check
step "yield check" python3 -I tools/yield_check.py inventory/functions.csv --check
step "test lint" python3 -I tools/test_lint.py
step "unit offsets" python3 -I tools/unit_offsets.py
step "queue tests" python3 -I tools/rlq/test_rlq.py
step "reach tests" python3 -I tools/test_reach.py
step "clippy" cargo clippy --locked --workspace --all-targets -- -D warnings
step "test" cargo test --locked --workspace
if [ "$coverage" = 1 ]; then
  step "coverage" bash -c 'cargo llvm-cov --locked --workspace --lcov --output-path target/lcov.info && cargo llvm-cov report --summary-only --fail-under-lines 90'
fi

echo "== all passed"
printf '%s\n' "${summary[@]}"
printf '%5ds  total\n' $((SECONDS - total))
