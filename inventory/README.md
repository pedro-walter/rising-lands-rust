# Inventory

## functions.csv
One row per function in `RISING.EXE`, regenerated from the Ghidra project by `tools/setup-re.sh`
(`tools/ghidra/ExportInventory.java` + `tools/abi.py` + `tools/inventory.py`). The bounds and the call
graph are exact; `status/batch/name/rust/notes` are the only columns a batch edits.

| column | meaning |
|---|---|
| `addr` | entry address |
| `region` | `game`, `crt` (Watcom C runtime, from `0x48d3c8`) or `thunk` (import jumps) |
| `size` | bytes in the function body (the sum of `ranges`, so inline data and padding are excluded) |
| `ranges` | body ranges as `start-end` pairs, space-separated (a switch body can be discontiguous) |
| `lines` | decompiled C lines (a rough measure of porting effort) |
| `level` | call-graph height: 0 = calls no game function |
| `n_callers`, `callees` | call graph, direct calls plus indirect targets that were resolved; a dispatcher also lists the targets of the pointer table it reads |
| `indirect` | `site=target,target` for an indirect call, `site>target,target` for a computed jump (a switch table), `?` when nothing resolves, and `table=target,...` for a constant function-pointer table the function dispatches through; entries separated by `;` |
| `fp` | x87 floating point seen in the function |
| `imports` | Windows/DirectX functions it calls |
| `abi` | register ABI, see below |
| `globals_r`, `globals_w` | global data it reads / writes, as `addr:size` tokens |
| `subsystem` | `ai`, `economy`, `objectives`, `crt` … when a `docs/re/` note or the region proves it; empty when the evidence is not clear |
| `status` | `todo`, `wip`, `ported` (difftest passes), `verified` (a lockstep scenario that runs it passes), `retired` (dead code or mis-split), `n/a` |
| `batch` | batch id that owns it |
| `name` | our name (snake_case, subsystem prefix) |
| `rust` | path of the Rust fn (`economy::stock::take`) |
| `notes` | one line; `DECOMPILE FAILED` marks the functions the decompiler gave up on |

### The `abi` column
`<inputs> -> <outputs>[; ret N]`, for example `eax,edx -> eax` or `eax,stack:8 -> eax; ret 8`.

* **inputs**: registers the function reads before it (definitely) writes them, in Watcom argument
  order (`eax`, `edx`, `ebx`, `ecx`, `esi`, `edi`, `ebp`). `stack:N` means N bytes of arguments on the
  stack, which the function pops itself.
* **outputs**: caller-saved registers (`eax`, `edx`, `ecx`) that a caller reads after the call, plus
  `st0` when the function can return with a value on the x87 stack. A register restored by a push/pop
  pair is preserved, not an output; a save-only push is not an input. `-` means no caller reads a
  result (typical for procedures, and for callbacks that only indirect sites reach).
* **`ret N`**: the bytes the return instruction pops, when it is not a plain `ret`.

The analysis is `tools/abi.py`: capstone disassembly, a control-flow graph per function, a forward
"definitely written" dataflow for the inputs and a backward "used before written" dataflow at every
call site for the outputs. It follows the Watcom convention that a call clobbers `eax`, `ecx` and `edx`.
It is an approximation (an unreachable `jmp` and a hand-written `#pragma aux` can confuse it), so the
P3 agent that ports a function confirms the ABI against the disassembly and adds argument names and
widths.

## coverage.csv
Every `.text` byte range that is not inside a function, with its classification:

| kind | meaning |
|---|---|
| `padding` | only `00`, `90` or `cc` bytes |
| `jump_table` | a table of 4-byte pointers into `.text` that code jumps through |
| `pointer_table` | the same, but nothing in the code references it directly |
| `string` | printable text (messages, format strings) |
| `data` | other data |
| `code` | instructions that no function covers: a recovery miss, which is a bug in `RecoverFunctions.java` |

`tools/abi.py` prints the byte totals per kind; the audit is clean when `code` is 0 bytes.

## globals.csv
Known global variables and tables. Seeded from `docs/re/`; extended by every batch. `rl-game/src/layout/`
mirrors it. The `globals_r`/`globals_w` columns of `functions.csv` are the machine-readable reference
list: a P3 batch moves the entries it needs into `globals.csv` with a name and a type.

The `refs` column is `<readers>r/<writers>w`, seeded from those data references by
`python3 -I tools/globals_refs.py`; it counts how many functions access the global (including an
address inside it when `size` is known).
