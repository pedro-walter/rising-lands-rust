# unicorn-engine-sys 2.1.5, patched for rising-lands

The crates.io `unicorn-engine-sys` 2.1.5 (GPL-2.0, see `COPYING`), used through `[patch.crates-io]` in
the workspace `Cargo.toml`. Two changes:

1. **Only the x86 target.** `qemu/target/*` other than `i386` and the other targets' rename headers
   (`qemu/<arch>.h`, `msvc/<arch>-softmmu`) are removed; `uc.c` still includes each target's
   `unicorn.h`, so those are kept. `rl-hybrid` asks `unicorn-engine` for `arch_x86` only. Enabling
   another `arch_*` feature will not build.
2. **Code hooks without the walk.** Stock Unicorn compiles a hooked instruction into a call of
   `helper_uc_tracecode`, which walks *every* `UC_HOOK_CODE` hook to find the ones covering the
   address. The game installs one code hook per ported function (hundreds), so each port call paid
   for a walk over all of them (`docs/VALIDATION_SPEED.md`). Now, when exactly one live hook covers
   the address at translation time, the translator emits `helper_uc_tracecode_one` with that hook
   and `uc->hooks_gen`, a counter that `uc_hook_add`/`uc_hook_del` bump for code and block hooks.
   At run time the helper calls the hook directly if the counter is unchanged (no hook was added or
   deleted since, so the walk would find that hook and only it, and it has not been freed), and
   otherwise falls back to the walk. Behaviour is the same as the walk in every case.

   Files: `include/uc_priv.h` (`hooks_gen`), `uc.c` (`uc_hook_add`, `uc_hook_del`,
   `helper_uc_tracecode_one`), `qemu/include/tcg/tcg-op.h` (`gen_uc_tracecode`),
   `qemu/target/i386/helper.h` (the helper's declaration). Each change is marked
   `rising-lands patch`.

Also dropped from the published crate: `.github`, the zig and go build files, `.gitignore`,
`Cargo.lock`. The build script is unchanged (cmake + a C compiler; on Windows MSVC also `ml64` for
`qemu/util/setjmp-wrapper-win32.asm`).

To upgrade Unicorn: unpack the new crate here, redo both changes (search for `rising-lands patch` in
this copy), and rerun `rl-tool validate all`.
