#!/bin/sh
# Compiler wrapper of `tools/reach.py build`: coverage counters in rl-game only (hot loops elsewhere would be
# several times slower, and every #[port] is in rl-game), and in the binary, which makes it write the counts.
rustc=$1
shift
case " $* " in
  *" --crate-name rl_game "* | *" --crate-name rising_lands "*) exec "$rustc" "$@" -C instrument-coverage ;;
esac
exec "$rustc" "$@"
