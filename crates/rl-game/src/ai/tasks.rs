//! The AI's tasks ([`Task`]), kept in the index-linked lists at [`TASK_LISTS`].

use super::routines::{self, StepCall};
use crate::layout::ai::{ListHeader, SCRIPT_ENTRIES, ScriptNode, TASKS_HEADER, TASKS_IN_USE, Task, task_list};
use crate::port::{Ctx, Mem, Regs, port};
use crate::rules::Fix;

/// Guest `0x47d98b`: the first task in list `list` of kind `kind` whose first `n` keys
/// ([`Task::keys`]) equal `k0` and the five stack arguments; its index, or -1. EDX is left as the scan left it: the
/// last kind read when it did not match, else the number of keys that matched (`kind` itself
/// when the list is empty).
#[port(
    0x47d98b,
    abi = "eax=list:u32, edx=kind:u32, ebx=n:i32, ecx=k0:u32 -> eax, edx",
    pop = 20,
    check = 0xd120_0d41,
    clobbers = "ebx, ecx, eflags"
)]
pub fn find(ctx: &mut Ctx, list: u32, kind: u32, n: i32, k0: u32) -> (i32, u32) {
    // Keys 1-5 are the five stack arguments, read only when `n` reaches them.
    let sp = ctx.sp();
    find_keys(ctx, list, kind, n, |ctx, k| if k == 0 { k0 } else { ctx.rd32(sp.wrapping_add(4 * k)) })
}

/// The task kind `kind` in `list` with the first `n` keys equal to `key(k)`, as in [`find`] but
/// with the keys given by the caller (Rust callers pass the five stack arguments here).
pub fn find_keys(ctx: &mut Ctx, list: u32, kind: u32, n: i32, key: impl Fn(&Ctx, u32) -> u32) -> (i32, u32) {
    let mut edx = kind;
    let mut cur = task_list(list).head(ctx);
    while cur != -1 {
        let t = Task::at(cur as u32);
        if t.addr == 0 {
            return (-1, edx);
        }
        edx = t.kind(ctx) as u32;
        if edx == kind {
            edx = 0;
            for k in 0..6u32 {
                if n > k as i32 && t.keys(ctx, k) == key(ctx, k) {
                    edx += 1;
                }
            }
            if edx == n as u32 {
                return (cur, edx);
            }
        }
        cur = t.next(ctx);
    }
    (-1, edx)
}

/// The index of the first task of kind `kind` in `list` whose first `n` keys equal `keys`, or -1
/// (what the AI's `find` calls with no stack arguments mean).
pub fn find_with(ctx: &mut Ctx, list: u32, kind: u32, n: i32, keys: [u32; 6]) -> i32 {
    find_keys(ctx, list, kind, n, |_, k| keys[k as usize]).0
}

/// Guest `0x47da54`: resets task `i` for a new use with `value`.
#[port(0x47da54, abi = "eax=i:u32, edx=value:u32", check = 0x00db_864a, clobbers = "eax, edx, eflags")]
pub fn reset(ctx: &mut Ctx, i: u32, value: u32) {
    let t = Task::at(i);
    t.set_b5e(ctx, 0);
    t.set_b5f(ctx, 1);
    t.set_w14(ctx, 0);
    t.set_value(ctx, value);
}

/// Guest `0x47d220`: sets up the lists of the 100 tasks (0x60 bytes): the list of free tasks links
/// every one, the five lists at [`TASK_LISTS`] start empty. Returns 0.
#[port(0x47d220, frame = 0x14, abi = "-> eax", check = 0xa375_a9d2, clobbers = "eflags")]
pub fn init_pool(ctx: &mut Ctx) -> u32 {
    super::lists::init(ctx, TASKS_HEADER.addr, Task::BASE, 0x64, 0x60, 1);
    for k in 0..5 {
        super::lists::init(ctx, task_list(k).addr, Task::BASE, 0x64, 0x60, 0);
    }
    0
}

/// Guest `0x47d7ec`: takes a free task for command `cmd` (not 0, below 0x40 when signed, with a
/// nonzero [`SCRIPT_ENTRIES`]) and sets it up: the used count rises, the links are -1, the kind is
/// `cmd`, the entry becomes its node ([`Task::node`]) and the rest is cleared ([`Task::wanted_kind`] is 0xff). Returns its index,
/// or -1 when `cmd` is out of range, has no entry or no task is free.
#[port(0x47d7ec, frame = 0x10, abi = "eax=cmd:i32 -> eax", check = 0x5980_719f, clobbers = "eflags")]
pub fn alloc(ctx: &mut Ctx, cmd: i32) -> i32 {
    if cmd == 0 || cmd >= 0x40 {
        return -1;
    }
    // A command below 0 reads before the table, as in the original.
    if SCRIPT_ENTRIES.get(ctx, cmd as u32) == 0 {
        return -1;
    }
    let i = super::lists::pop_front(ctx, TASKS_HEADER.addr);
    if i != -1 {
        let t = Task::at(i as u32);
        let used = TASKS_IN_USE.get(ctx).wrapping_add(1);
        TASKS_IN_USE.set(ctx, used);
        t.set_parent(ctx, u32::MAX);
        t.set_next_waiting(ctx, -1);
        t.set_kind(ctx, cmd as u16);
        let entry = SCRIPT_ENTRIES.get(ctx, cmd as u32) as u32;
        t.set_sub_command(ctx, 0);
        t.set_b5e(ctx, 0);
        t.set_b5f(ctx, 0);
        t.set_wanted(ctx, 0);
        t.set_wanted_kind(ctx, 0xff);
        t.set_w14(ctx, 0);
        t.set_node(ctx, entry);
    }
    i
}

/// What [`run_list`] returns for a task that failed or ended in a failing branch, a branch that
/// ended with the result "yes", and (as the whole run's result) a run that left no task in use.
const TASK_FAILED: u32 = 0x1a1a_000c;
const TASK_ENDED: u32 = 0x1a1a_000d;
const NO_TASKS: u32 = 0x1a1a_000e;

/// The value of argument `k` of script node `node` for task `t`: one of the task's [`Task::values`]
/// (the nibble at bit `8 + 4k` of the node's flags, 1-15) or, for 0, the node's constant.
fn node_arg(ctx: &Ctx, node: ScriptNode, t: Task, k: u32) -> u32 {
    let sel = (node.flags(ctx) >> ((8 + 4 * k) & 31)) & 0xf;
    if sel > 0 { t.values(ctx, sel - 1) } else { node.constant(ctx) }
}

/// Stores `value` in the result slot (the low nibble of the node's flags) of task `t`, if any.
fn store_result(ctx: &mut Ctx, node: ScriptNode, t: Task, value: u32) {
    let slot = node.flags(ctx) & 0xf;
    if slot != 0 {
        t.set_values(ctx, slot - 1, value);
    }
}

/// Tells the parent task `parent` (unless -1) to run again at once, with `value` as its result.
fn wake_parent(ctx: &mut Ctx, parent: u32, value: Option<u32>) {
    if parent as i32 == -1 {
        return;
    }
    let p = Task::at(parent);
    if let Some(v) = value {
        p.set_value(ctx, v);
    }
    p.set_b5e(ctx, 0);
    p.set_b5f(ctx, 1);
}

/// The most script nodes a task runs in one tick with fix C46. In normal play it is 50 at most.
const NODE_LIMIT: u32 = 2000;
/// How many runs a task rests that has reached [`NODE_LIMIT`] (a second of the game).
const REST: u32 = 30;
/// The waiting byte ([`Task::b5e`]) of a task that rests; the original writes 0 and 1. It counts down like
/// one that waits, but then goes on with the node it stopped before instead of taking a result for it.
const RESTING: u8 = 2;

/// Fix C46: puts task `cur` (`t`), which has run [`NODE_LIMIT`] nodes, to rest before its next
/// one, and says so on the console, once until the task gets out of its loop ([`run_list`]).
fn rest(ctx: &mut Ctx, cur: u32, t: Task) {
    t.set_b5e(ctx, RESTING);
    t.set_w14(ctx, REST);
    if ctx.state().stuck_tasks.contains(&cur) {
        return;
    }
    ctx.state_mut().stuck_tasks.push(cur);
    let (clan, kind, node) = (t.clan(ctx), t.kind(ctx), t.node(ctx));
    let keys: Vec<u32> = (0..Task::VALUES_LEN).map(|k| t.values(ctx, k)).collect();
    eprintln!(
        "[ai] endless script: clan {clan}, task {cur}, command {kind:#x}, node {node}, values {keys:x?}; \
         it rests (C46)"
    );
}

/// Runs the script of task `cur` (`t`) until it waits or ends. Returns what the run loop
/// tests: [`TASK_FAILED`] and [`TASK_ENDED`] end the task; anything else keeps it.
/// `frame` is the address of the original's frame, where the arguments of a native step go.
fn run_task(ctx: &mut Ctx, frame: u32, cur: u32, t: Task) -> u32 {
    let mut t = t;
    if t.b5e(ctx) != 0 {
        // Waiting: the counter runs down by one per call.
        let w = t.w14(ctx) as i32;
        if w <= 0 {
            return 0;
        }
        t.set_w14(ctx, (w - 1) as u32);
        if w - 1 > 0 {
            return 0;
        }
        let rested = t.b5e(ctx) == RESTING && ctx.rules().has(Fix::C46);
        t.set_b5e(ctx, 0);
        if !rested {
            t.set_b5f(ctx, 1);
            t.set_value(ctx, 1);
        }
        t.set_w14(ctx, 0);
    }
    let mut nodes = 0u32;
    loop {
        if nodes == NODE_LIMIT && ctx.rules().has(Fix::C46) {
            rest(ctx, cur, t);
            return 0;
        }
        nodes = nodes.wrapping_add(1);
        let mut node = ScriptNode::at(t.node(ctx));
        let result = if t.b5f(ctx) == 0 {
            let cmd = node.routine(ctx);
            let n = (node.flags(ctx) >> 4) & 0xf;
            if cmd < 0x40 {
                // A sub-task: its arguments are the values of this node.
                let child = alloc(ctx, cmd as i32);
                if child == -1 {
                    return TASK_FAILED;
                }
                let c = Task::at(child as u32);
                for k in 0..n {
                    let v = node_arg(ctx, node, t, k);
                    c.set_values(ctx, k, v);
                }
                let b = t.clan(ctx);
                c.set_clan(ctx, b);
                let next = t.next(ctx);
                c.set_next(ctx, next);
                t.set_next(ctx, child);
                c.set_w14(ctx, 0);
                c.set_parent(ctx, cur);
                let w = node.command(ctx);
                t.set_b5e(ctx, 1);
                t.set_sub_command(ctx, w);
                return 0;
            }
            // A native step: its arguments go on the frame, the task's byte and index after them.
            for k in 0..n {
                let v = node_arg(ctx, node, t, k);
                ctx.wr32(frame + 4 + 4 * k, v);
            }
            let (kind, args) = (t.clan(ctx) as u32, frame + 4);
            ctx.wr32(frame + 0x20, kind);
            ctx.wr32(frame + 0x24, cur);
            let call = StepCall { args, node: node.addr, task: t.addr };
            // The call is made from the frame itself (the port's reserved stack ends below it).
            let result = ctx.with_stack(4u32.wrapping_neg(), |ctx, _| {
                routines::step(ctx, cmd, call).unwrap_or_else(|| {
                    // A function that is no step of the original's script: called by its address, with the
                    // registers the original has there; it reads two of them back.
                    let regs =
                        Regs { eax: args, edx: call.node, edi: call.task, esi: n, ebx: 8 + 4 * n, ..Regs::default() };
                    let regs = ctx.call(cmd, regs, &[]);
                    (node, t) = (ScriptNode::from_addr(regs.edx), Task::from_addr(regs.edi));
                    regs.eax
                })
            });
            if t.b5e(ctx) != 0 {
                return 0;
            }
            store_result(ctx, node, t, result);
            result
        } else {
            // Resuming after a sub-task: its result is in [`Task::value`].
            if t.sub_command(ctx) != 0 {
                t.set_sub_command(ctx, 0);
            } else {
                let v = t.value(ctx);
                store_result(ctx, node, t, v);
            }
            t.set_b5f(ctx, 0);
            t.value(ctx)
        };
        let next = if result == 0xffff_ffff { node.next_if_no(ctx) } else { node.next(ctx) };
        match next {
            0 | 3 => return TASK_FAILED,
            1 => {
                wake_parent(ctx, t.parent(ctx), Some(1));
                return TASK_ENDED;
            }
            2 => {
                wake_parent(ctx, t.parent(ctx), Some(0xffff_ffff));
                return TASK_ENDED;
            }
            _ => t.set_node(ctx, next),
        }
    }
}

/// Guest `0x47d314`: the script executor. Runs every task of the list whose header is at `list`
/// (the head index is its first dword): a waiting task counts down; one that is ready runs
/// script nodes until it waits or ends ([`run_task`]): a node whose command is below 0x40
/// starts a sub-task of that kind with the node's arguments, a node with a native function
/// calls it with a pointer to its arguments (its result goes to the task's slot and picks the
/// next node, -1 taking the node's other branch); the next-node values 0 and 3 end the task as
/// failed, 1 and 2 as succeeded or failed for the parent, which is woken. An ended task is taken
/// out of the list and given back to the free list. Returns 0, or 0x1a1a000e when no task is
/// left in use.
///
/// A script can go round for ever without a wait, and the game stops: with fix C46 its task rests for a
/// second after [`NODE_LIMIT`] nodes and then goes on where it was. It is not given up, since only
/// the script itself gives back what the task holds (squads, reserved ground, battles).
#[port(0x47d314, abi = "eax=list:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn run_list(ctx: &mut Ctx, list: u32) -> u32 {
    // Six saved registers, 0x3c bytes of locals and the saved EAX.
    ctx.with_stack(0x58, |ctx, _| {
        let frame = ctx.sp();
        let mut cur = ListHeader::from_addr(list).head(ctx) as u32;
        while cur as i32 != -1 {
            let t = Task::at(cur);
            let next = t.next(ctx) as u32;
            let code = run_task(ctx, frame, cur, t);
            if !ctx.state().stuck_tasks.is_empty() && t.b5e(ctx) != RESTING {
                ctx.state_mut().stuck_tasks.retain(|&i| i != cur);
            }
            if code == TASK_FAILED || code == TASK_ENDED {
                let parent = t.parent(ctx);
                wake_parent(ctx, parent, None);
                super::lists::remove(ctx, list, cur as i32);
                super::lists::push_front(ctx, TASKS_HEADER.addr, cur as i32);
                let used = TASKS_IN_USE.get(ctx).wrapping_sub(1);
                TASKS_IN_USE.set(ctx, used);
            }
            cur = next;
        }
        if TASKS_IN_USE.get(ctx) == 0 { NO_TASKS } else { 0 }
    })
}

/// Guest `0x47d920`: starts a task of kind `cmd` in list `list` (0-4, [`TASK_LISTS`]) with the
/// six keys ([`Task::keys`]), the list number in [`Task::clan`]; its index, or -1 when none
/// can be allocated ([`alloc`]).
#[port(
    0x47d920,
    frame = 0x8,
    abi = "eax=list:u32, edx=cmd:i32, ebx=k0:u32, ecx=k1:u32, stack0=k2:u32, stack1=k3:u32, stack2=k4:u32, stack3=k5:u32 -> eax",
    check = 0xa09a_c076,
    clobbers = "edx, ebx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn add(ctx: &mut Ctx, list: u32, cmd: i32, k0: u32, k1: u32, k2: u32, k3: u32, k4: u32, k5: u32) -> i32 {
    let i = alloc(ctx, cmd);
    if i == -1 {
        return -1;
    }
    let t = Task::at(i as u32);
    if t.addr == 0 {
        return -1;
    }
    for (k, v) in (0..).zip([k0, k1, k2, k3, k4, k5]) {
        t.set_keys(ctx, k, v);
    }
    t.set_clan(ctx, list as u8);
    super::lists::push_back(ctx, task_list(list).addr, i);
    i
}

/// Guest `0x47da39`: puts task `i` to sleep: it waits ([`Task::b5e`]) with the counter
/// [`Task::w14`] set to `wait`.
#[port(0x47da39, abi = "eax=i:u32, edx=wait:u32", check = 0x00db_864a, clobbers = "eax, edx, eflags")]
pub fn sleep(ctx: &mut Ctx, i: u32, wait: u32) {
    let t = Task::at(i);
    t.set_b5e(ctx, 1);
    t.set_w14(ctx, wait);
}
