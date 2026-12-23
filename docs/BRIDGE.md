# The bridge: moving a subsystem into a struct (P6-15)

Ports reach moved state with `ctx.state()` / `ctx.state_mut()` (`rl-game/src/bridge.rs`: `State`). Hashes, dumps, saves, the console,
recordings and the network still look at the original's addresses, so the struct writes itself back there (**export**) before they
look and reads itself again (**import**) afterwards. Either the struct or guest memory holds the truth, never both; using the
struct at the wrong time panics. The original's memory (the **shadow**) stays allocated.

## Steps for a slice

1. The fields must be whole fields of `digest/table.rs`, with their addresses in `refs`. Split a field there first if it moves in two steps.
2. Write the struct and its `Part`: `fields`, `size` (0 while the heap block is not allocated), `read` and `write` at the original's
   offsets, unused bytes included. An address becomes a `Ref` (`reference`). Add it to `State` and to its `parts` and `parts_mut`.
   This gives export, import and the digest.
3. **Delete the `Global`, `Array` or `view!` of the moved fields**, so that the compiler lists every use. Raw numbers it cannot see: grep the
   addresses, and let the check find the rest.
4. Code that needs the original's bytes goes into `ctx.with_memory(..)` (it may call no port that uses the struct): the tables a save
   writes and a load reads; a moved heap block, **from before it is freed or until after it is allocated** (a block's old bytes are hashed
   when it is used again, and the original does not clear them).
5. Host code (`rl-hybrid`, `rising-lands`) that reads a moved field: `core.with_memory(..)`, or `core.bridge.state()` if it runs every frame.

## Checks

* `RL_BRIDGE_CHECK=1` stops the run and names the field when a part leaves a byte out of `export` or `import`, when a byte does not come back
  as it was, and at any access of a moved field's old place. The shadow holds the pattern 0xa5 meanwhile. **Without it, a port that writes
  the old place can pass every hash.** `rl-tool validate` and `replay --twice` set it in the second run; `mp-pair` passes it on.
* An access through host services (surfaces, sound buffers, COM objects; `GuestRam`) does not pass the guard. The pattern shows a write there
  at the next export; a read gets the pattern.
* Once per slice, break it by hand: leave a field out of `write`, read an old address in a port; see the second run stop.
* The difftest fills the struct from the read set (unknown bytes: the pattern) and counts what changed as writes. Heap blocks: P6-16.
