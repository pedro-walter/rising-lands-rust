# The bridge: moving a subsystem into a struct (P6-15)

Ports reach moved state with `ctx.state()` / `ctx.state_mut()` (`rl-game/src/bridge.rs`: `State`). Hashes, dumps, saves, the console,
recordings and the network still look at the original's addresses, so the struct writes itself back there (**export**) before they
look and reads itself again (**import**) afterwards. Either the struct or guest memory holds the truth, never both; using the
struct at the wrong time panics. The original's memory (the **shadow**) stays allocated.

State that the original does not have is a plain field of `State`. One that belongs to the game (P6-49: rally points, queues) goes into `State::extra` (`savegame/extra.rs`, P6-41), and with that
into saved games, the state hashes and the network's check, resync and computer clans' ticks; a load and a new map clear it. An empty one changes no hash and no save.

## Steps for a slice

1. The fields must be whole fields of `digest/table.rs`, with their addresses in `refs`. Split a field there first if it moves in two steps.
2. Before a table moves, `sealed` in its view (`view! { pub Building @ 0x49a0c8, sealed, stride 0x114, .. }`, P6-62) keeps its addresses private to the view's module: the compiler finds every port that passes one on, and what they need instead is a handle (`List`, `IndexPlace`, `SavedOccupant`).
   A table in a heap block is known by its pointer only: the port's conversion of a register is `FromReg::from_call(ctx, v)`, and it finds the record with `ctx.find_field(p, ..)` (P6-75, `layout::units::Unit::with_load_at`);
   the way back, for a result or an argument of a call, is `IntoReg::into_call(self, ctx)` (P6-76), and `Unit::address(m)` takes the memory for the same reason. Not `ctx.reference(..)` there: for a block that a fixture
   does not know it takes the address for the block's start, which is wrong for the address of a field.
   For a table, write `owned` into its view: `view! { pub Projectile, owned ProjectileRecord, stride 0x38 { .. } }` makes the struct `ProjectileRecord`, every
   byte in it, and turns `Projectile` into the index of a record with the accessors it had, so that `r.frame(ctx)` stays as it is; `ctx` finds the table
   by `impl Table<ProjectileRecord> for Ctx`. `Projectile::from_addr`, `.addr` and `.offset` are gone: the compiler lists what used them. Fields may overlap and
   come in any order: the longest has the place in the struct, the others are bytes of it and have accessors only (P6-61). Not made yet: `f64` and addresses of fields (`.._addr`).
   An index past the end of an array *in* a record goes on as in the original, in the record's other bytes and then behind it (P6-63); in a table without a place in memory it panics.
   A table at a fixed address keeps its base and count (`view! { pub Storage @ 0x4dfb2c, owned StorageRecord, stride 6, count 4 { .. } }`, P6-31): the original
   does not check a clan, and a handle past the count is the memory there, as in the original.
   A table in a heap block names its pointer, `view! { pub Player @ *PLAYERS_PTR.addr, owned PlayerRecord, stride 0x14, count 5 { .. } }`, and goes on in memory from there
   ("nobody", 0xffff, too). It panics only for a record within the count while the block is not allocated. Where the place past the end is another moved part's, its struct has the value and gets it
   (`rl_mem::Beyond`; P6-61). A plain address computed by hand still needs `with_memory` (`players::beyond`: an attitude past the fourth). **Look at the unchecked tables in front of the moved one too**: what runs past them reads the old place (`sections::field`), and so does a negative index
   that the original cuts to 16 bits, 64 KB further on (`buildings::sequence_byte_reg`, P6-63). An address from a register that is nobody's handle goes through `port::ByAddress`, with a check of the range first (`layout::buildings::in_old_tables`, `units::table::touches`, which asks `find_field`: a read of the pointer that the original does not make fails the difftest): it copies the whole part for each access.
   Write the `Part`: `fields`, `size` (0 while the heap block is not allocated), `read` and `write` at the original's
   offsets. An address becomes a `Ref` (`reference`). Add it to `State` and to its `parts` and `parts_mut`.
   This gives export, import and the digest. Model: `projectiles.rs`.
3. **Delete the `Global`, `Array` or `view!` of the moved fields**, so that the compiler lists every use. Raw numbers it cannot see: grep the
   addresses, and let the check find the rest.
4. Code that needs the original's bytes goes into `ctx.with_memory(..)` (it may call no port that uses the struct): the tables a save
   writes and a load reads; a moved heap block, **from before it is freed or until after it is allocated** (a block's old bytes are hashed
   when it is used again, and the original does not clear them). The original leaves the pointer of a freed block as it is: note that it is freed and answer no `fields`
   until it is allocated again, or an import takes the bytes of the block's next user. The import after the free finds no block and empties a table of the heap: put the records back, for whoever still asks (`units::tables::free_tables`; `m01-calls`).
   **One `with_memory` around a loop, not one per record**: each copies every part there and back. A loop that mixes file calls with fields is split: first all the records in memory, then what ports do with each, in the structs
   (`savefile::read_units_resetting`, P6-76). What the original sets in a record between two file calls can be set in memory (`Unit::reset_loaded_in_memory`).
5. Host code (`rl-hybrid`, `rising-lands`) that reads a moved field: `core.with_memory(..)`, or `core.bridge.state()` if it runs every frame. What has not moved is read directly.
   What itself runs on exported memory (the console) has no handles there: read and change whole records as bytes (`players::in_memory`, `change_in_memory`).

## Checks

* `RL_BRIDGE_CHECK=1` stops the run and names the field when a part leaves a byte out of `export` or `import`, when a byte does not come back
  as it was, and at any access of a moved field's old place. The shadow holds the pattern 0xa5 meanwhile. **Without it, a port that writes
  the old place can pass every hash.** `rl-tool validate` and `replay --twice` set it in the second run; `mp-pair` passes it on.
* **Host services that fill or read a record** (a file read into a unit, `savefile::read_units`; a file written from it) need `ctx.with_memory(..)` around the call: they know only addresses. The difftest names them
  ("an import's write to the old place"). This was all that failed in the prototype of P6-60 (P6-61).
* An access through host services (surfaces, sound buffers, COM objects; `GuestRam`) does not pass the guard. The pattern shows a write there
  at the next export; a read gets the pattern.
* Without the check the shadow is as fresh as the last hash, so in a replay a save that forgets `with_memory` writes the right bytes: only the second run of `--twice` sees it (P6-31).
  In unit tests the shadow holds the pattern after each `with_memory`, and the old places of the buildings and the units panic outside it (`FlatBackend::guard`, P6-63: a test that still writes there would otherwise pass for nothing).
  A `FlatBackend` has a unit table from its first context on: 800 empty records and a block at 22 MB in the heap, behind the 20 MB that the start-up asks for (P6-76). A test takes `Unit::at(slot)` and needs no table of its own.
* **A value that `export` gets wrong is no error of the check where the memory holds 0 there**: `import` compares the struct with the bytes `export` wrote. Only the state hash and the fixtures see it,
  so a scenario must have the field in use.
* Once per slice, break it by hand: leave a field out of `write`, read an old address in a port; see the second run stop.

## Fixtures (P6-16)

The difftest fills the structs from what the original read and counts what changed in them as writes (`rl-game/src/difftest/moved.rs`). It needs
nothing per slice but these:

* **A port that the original calls with a record's address**: take it as `ctx.reference(p, &["projectiles.records"])`, which gives the field and the offset in it;
  `ctx.address(..)` is the way back, for a result. Split such a port: the `#[port]` converts, the function that Rust calls takes the record, under `ctx.push_call(4, ..)`
  if it calls others, so that the stack stays as deep (`projectiles::arrive`). Do it first in the
  port: where the original read no pointer to the block, the first such address says where the block is.
* A struct must take any bytes and give them back: what the original did not read is a filling. No enum or `bool` that refuses a value.
* An access of an old place is an error, with or without effect. Code inside `ctx.with_memory(..)` is free to.
* A port may look at more bytes than the original did, as long as they have no effect: such a call runs twice, with two fillings, and must pass with both.
* A part is loaded and put back by pages of 4 KiB: one that neither the fixture nor the port touched is filled, or passed over if it still has the filling, without a look at each byte (P6-61). A big part costs
  little more than its known pages.
* A call that makes 65,536 reads outside its read set is stopped and fails (`MAX_STRAY_READS`): one that looks for an end in unknown memory used up the machine's.
* A null pointer: the field is empty. A pointer that is not in the read set: all its bytes are unknown.
* Not built: blocks whose size is only in the heap's header (`count` 0 in the table: the sound banks), pictures, knowing that a block was freed during the call, and
  generic code (`memcpy`) whose fixture works on a moved field that is not in a heap block. Where a port that Rust does not call by address is
  recorded with such a field, the `#[port]` alone goes through `ctx.with_memory(..)` (`savefile::write_port`) or finds the field with `ctx.reference(..)`
  (`misc::bits::set_bit_at`); the function that Rust calls stays strict.

The ignored test of `crates/rl-game/src/difftest/moved_tests.rs` puts what the original did in every recorded call that touches the projectiles, the economy, the players, the buildings or the units through the structs, without the ports:
`RL_FIXTURES=<dir> cargo test --release -p rl-game recorded_calls -- --ignored --nocapture`.

**Ledger.** What cannot go through is retired in `inventory/retired_fixtures.csv`: address, which calls, what the adapter lacks, the unit test that checks it instead (it must exist).
Never because it fails, and no file is edited or deleted. `rl-tool` and the queue leave those calls out and count them. Fixtures of a function that has no port
any more fail until they are in the ledger.
