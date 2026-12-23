#!/usr/bin/env bash
# Runs the game with the settings in a config file, so the RL_* variables are not typed each time.
# Config: $RL_CONFIG, or ~/.config/rising-lands/env (see the comments in that file).
# Extra arguments go to the game, e.g. tools/run-game.sh --new-game
set -euo pipefail

config="${RL_CONFIG:-$HOME/.config/rising-lands/env}"
if [[ -f $config ]]; then
    set -a
    # shellcheck disable=SC1090
    source "$config"
    set +a
fi

cd "$(dirname "$0")/.."
exec cargo run --release -p rising-lands -- "$@"
