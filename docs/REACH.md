# Which scenarios reach which function (P6-18)

A short check while iterating: only the scenarios that run the code in question, once each, and the difftest of its
ports. **It is not the gate**: a merge needs the full `validate all`.

```bash
cargo build --release --workspace                             # as for any validate
target/release/rl-tool validate --reach unit_walk             # inventory name, Rust name or module::name
target/release/rl-tool validate --reach 0x40fd95,hud/panels.rs   # addresses, source files or folders
target/release/rl-tool validate --reach changed               # only what changed since the map was made
tools/reach.py select changed                                 # just print the selection
tools/reach.py unreached [--list]                             # ported functions no scenario runs
```

A named function that no scenario reaches makes the whole check run, and so does a source file that holds one (about
a third of `rl-game`'s files): while iterating, `changed` or function names are the narrower choice.

## The map

`tools/reach.py build` (one command, about 3 minutes; needs `RL_INSTALL`, `RL_DISC`, `llvm-tools-preview`) builds the
game with coverage counters in `rl-game` (`target/reach`; the normal build is untouched), replays every `scenarios/*.rec`
4 at a time, requires each to match its hashes, and writes `local/reach/map.json.gz` of the main checkout (< 1 MB; not
committed: it holds line numbers and a copy of `rl-game`'s sources). Source-based coverage counts direct Rust calls and
inlined functions alike. Refresh it after a merge and after new scenarios.

## Stale maps

The map is compared with the working tree at every use, so an old one costs time, not safety:

* a change inside a mapped function adds that function to the selection (a run is the same as before up to the first
  call of a changed function, so no other scenario can differ);
* comments, blank lines and inline test modules do not count;
* anything it cannot bound runs **everything**: a change outside a function (consts, types, attributes, a new
  function), in a `const fn`, in a new or removed file, or in any other crate, `Cargo.*` or `vendor/`;
* so does an unknown name, a function that no scenario reaches (the replays cannot check it), or no map;
* a scenario that is new or re-recorded since the map always runs.

Limits: `rl-tool` itself (the checker) is not watched, and only the replays and the difftest are selected, not
`cargo test`, multiplayer pairs or CI.
