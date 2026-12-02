# P3-HL-S11: music handle free (1 function, one left open)

status: done
claimed by: local review session (2 Dec)

Addresses:

* `0x489f76` — frees the music channel's handle slot (`0x521fc0`), then clears `sound_music_on` and
  `0x521f8c`. Ported as `sound::free_music_handle`. Difftest passes (9 fixtures).
* `0x48ac53` — stops a playing buffer and releases its COM object. **Not ported.** The difftest cannot
  run it: it makes guest COM calls (refused by the harness), and it leaves a stack-residue read
  (`0xf0ffd94`). Its callees (`0x48b794`, `0x48be90`, `0x48bf74`) are `unverified` for the same reason.
  Needs a harness change for COM calls, or a decision to verify by lockstep replay only.

## Result

One ported (`0x489f76`). `0x48ac53` left `todo`, see above. The attempted port was removed, not committed.
