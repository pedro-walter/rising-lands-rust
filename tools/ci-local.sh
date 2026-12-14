#!/usr/bin/env bash
# Runs the checks of .github/workflows/ci.yml on this machine, with the time each one took.
# Covers the Linux x86_64 jobs only: Windows, macOS and Linux ARM still need GitHub Actions.
# Coverage is report-only in CI as well, so it runs only with --coverage.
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
step "fmt" cargo fmt --all --check
step "yield check" python3 -I tools/yield_check.py inventory/functions.csv --check
step "clippy" cargo clippy --locked --workspace --all-targets -- -D warnings
step "test" cargo test --locked --workspace
step "clippy (emu)" cargo clippy --locked --workspace --all-targets --features emu -- -D warnings
step "test (emu)" cargo test --locked --workspace --features emu
if [ "$coverage" = 1 ]; then
  step "coverage" bash -c 'cargo llvm-cov --locked --workspace --features emu --lcov --output-path target/lcov.info && cargo llvm-cov report --summary-only'
fi

echo "== all passed"
printf '%s\n' "${summary[@]}"
printf '%5ds  total\n' $((SECONDS - total))
