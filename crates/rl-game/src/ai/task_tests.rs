//! Tests of [`super::tasks`]: the executor of the script ([`run_list`]) on small scripts made of
//! real steps, and the search of a task by its keys.

use super::tasks::*;
use super::test_world::*;
use crate::layout::ai::*;
use crate::port::{Ctx, Mem};

/// The steps used: the addresses of [`super::steps::add`], `equal`, `subtract` and `wait`.
const ADD: u32 = 0x4812ac;
const EQUAL: u32 = 0x481280;
const ASSIGN: u32 = 0x4812f4;
const WAIT: u32 = 0x47da7a;
/// Where a node goes to end its task: well, or badly for its parent; or give it up.
const DONE: u32 = 1;
const SORRY: u32 = 2;
const GIVE_UP: u32 = 0;
const NODES: u32 = 0x514910;
/// What [`run_list`] answers when no task is left.
const EMPTY: u32 = 0x1a1a_000e;
const KIND: u32 = 5;

fn list_at(n: u32) -> u32 {
    TASK_LISTS + 0x10 * n
}

/// Node `i` runs `routine` (a step, or a task kind below 0x40) with the arguments in the task's
/// slots `args` (0: the node's constant), storing the result in slot `out` (0: nowhere), and goes on
/// to `yes`, or to `no` when the result is -1.
#[allow(clippy::too_many_arguments)]
fn node(ctx: &mut Ctx, i: u32, routine: u32, args: &[u32], out: u32, constant: u32, yes: u32, no: u32) {
    let mut flags = out | (args.len() as u32) << 4;
    for (k, &slot) in (0..).zip(args) {
        flags |= slot << (8 + 4 * k);
    }
    for (off, v) in [routine, flags, yes, no, constant].into_iter().enumerate() {
        ctx.wr32(NODES + i * 0x14 + 4 * off as u32, v);
    }
}

/// Tasks of `kind` start at node `i`.
fn entry(ctx: &mut Ctx, kind: u32, i: u16) {
    SCRIPT_ENTRIES.set(ctx, kind, i);
}

fn start(ctx: &mut Ctx, kind: u32, keys: [u32; 3]) -> u32 {
    let i = add(ctx, CLAN, kind as i32, keys[0], keys[1], keys[2], 0, 0, 0);
    assert_ne!(i, -1);
    i as u32
}

fn run(ctx: &mut Ctx) -> u32 {
    run_list(ctx, list_at(CLAN))
}

fn listed(ctx: &Ctx) -> Vec<u32> {
    let mut found = vec![];
    let mut i = ListHeader::from_addr(list_at(CLAN)).head(ctx);
    while i != -1 {
        found.push(i as u32);
        i = Task::at(i as u32).next(ctx);
    }
    found
}

fn key(ctx: &Ctx, task: u32, k: u32) -> u32 {
    Task::at(task).keys(ctx, k)
}

#[test]
fn a_task_runs_its_steps_until_it_ends_and_is_given_back() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    entry(c, KIND, 10);
    // slot 3 = slot 1 + slot 2, then "is slot 3 the constant 9?".
    node(c, 10, ADD, &[1, 2], 3, 0, 11, GIVE_UP);
    node(c, 11, EQUAL, &[3, 0], 0, 9, 12, 13);
    node(c, 12, ASSIGN, &[0], 4, 100, DONE, GIVE_UP);
    node(c, 13, ASSIGN, &[0], 4, 200, DONE, GIVE_UP);
    let yes = start(c, KIND, [4, 5, 0]);
    let no = start(c, KIND, [4, 6, 0]);
    let free = TASKS_HEADER.len(c);
    assert_eq!(run(c), EMPTY);
    assert_eq!([2, 3].map(|k| key(c, yes, k)), [9, 100]);
    assert_eq!([2, 3].map(|k| key(c, no, k)), [10, 200]);
    assert_eq!((listed(c), TASKS_HEADER.len(c)), (vec![], free + 2));
    // Both are free for a new task again.
    assert_eq!(start(c, KIND, [0; 3]), no);
}

#[test]
fn every_end_of_a_script_frees_its_task() {
    for end in [GIVE_UP, DONE, SORRY, 3] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        entry(c, KIND, 10);
        node(c, 10, ASSIGN, &[0], 1, 7, end, GIVE_UP);
        let t = start(c, KIND, [0; 3]);
        assert_eq!((run(c), listed(c), key(c, t, 0)), (EMPTY, vec![], 7), "end {end}");
    }
}

#[test]
fn a_waiting_task_counts_down_and_goes_on_with_yes() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    entry(c, KIND, 10);
    node(c, 10, WAIT, &[0], 1, 3, 11, SORRY);
    node(c, 11, ASSIGN, &[0], 2, 7, DONE, GIVE_UP);
    let t = start(c, KIND, [0; 3]);
    // The task the step puts to sleep is named by the arguments: this one.
    for (runs, left) in [(1, 3), (2, 2), (3, 1)] {
        assert_eq!((run(c), Task::at(t).w14(c), Task::at(t).b5e(c)), (0, left, 1), "run {runs}");
        assert_eq!(key(c, t, 1), 0);
    }
    assert_eq!(run(c), EMPTY);
    // The result of the wait, 1, is what the resumed node stores.
    assert_eq!([0, 1].map(|k| key(c, t, k)), [1, 7]);
}

#[test]
fn a_task_asleep_without_a_count_stays() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    entry(c, KIND, 10);
    node(c, 10, ASSIGN, &[0], 1, 7, DONE, GIVE_UP);
    let t = start(c, KIND, [0; 3]);
    sleep(c, t, 0);
    assert_eq!((run(c), run(c)), (0, 0));
    assert_eq!((listed(c), key(c, t, 0)), (vec![t], 0));
    reset(c, t, 1);
    assert_eq!((Task::at(t).b5e(c), Task::at(t).b5f(c), Task::at(t).w14(c), Task::at(t).value(c)), (0, 1, 0, 1));
    assert_eq!(run(c), EMPTY);
}

#[test]
fn a_reset_task_takes_the_other_way_on_no() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    entry(c, KIND, 10);
    node(c, 10, ASSIGN, &[0], 1, 7, 11, 12);
    node(c, 11, ASSIGN, &[0], 2, 1, DONE, GIVE_UP);
    node(c, 12, ASSIGN, &[0], 2, 2, DONE, GIVE_UP);
    let t = start(c, KIND, [0; 3]);
    reset(c, t, u32::MAX);
    assert_eq!(run(c), EMPTY);
    // The resumed node's answer is stored in its slot, and picks the way.
    assert_eq!([0, 1].map(|k| key(c, t, k)), [u32::MAX, 2]);
}

/// The highest kinds are still sub-tasks.
const SUB: u32 = 0x3f;

/// A parent (kind 6) that runs a sub-task of kind 5 with its slot 1 as the argument, then notes in
/// slot 2 whether it succeeded.
fn parent_and_child(ctx: &mut Ctx, child_end: u32) -> u32 {
    entry(ctx, 6, 20);
    node(ctx, 20, SUB, &[1], 3, 0, 21, 22);
    node(ctx, 21, ASSIGN, &[0], 2, 1, DONE, GIVE_UP);
    node(ctx, 22, ASSIGN, &[0], 2, 2, DONE, GIVE_UP);
    entry(ctx, SUB, 30);
    node(ctx, 30, ASSIGN, &[1], 2, 0, child_end, GIVE_UP);
    start(ctx, 6, [44, 0, 0])
}

#[test]
fn a_sub_task_gets_the_arguments_and_tells_the_parent_how_it_ended() {
    for (end, noted) in [(DONE, 1), (SORRY, 2)] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let parent = parent_and_child(c, end);
        let free = TASKS_HEADER.len(c);
        assert_eq!(run(c), 0);
        // The parent sleeps until the child, listed right after it, is done.
        let &[p, child] = &listed(c)[..] else { panic!() };
        assert_eq!((p, Task::at(parent).b5e(c), TASKS_HEADER.len(c)), (parent, 1, free - 1));
        assert_eq!(key(c, child, 0), 44);
        assert_eq!(c.rd8(Task::at(child).addr + 0x5c), CLAN as u8, "the list's number");
        // The child runs after the parent in the same pass.
        assert_eq!((run(c), listed(c)), (0, vec![parent]));
        assert_eq!(key(c, child, 1), 44);
        assert_eq!(run(c), EMPTY);
        // The sub-task's node stores nothing of its own.
        assert_eq!([1, 2].map(|k| key(c, parent, k)), [noted, 0], "end {end}");
    }
}

#[test]
fn a_parent_of_a_sub_task_that_gave_up_takes_the_last_result() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let parent = parent_and_child(c, GIVE_UP);
    run(c);
    run(c);
    assert_eq!((listed(c), Task::at(parent).b5f(c), Task::at(parent).value(c)), (vec![parent], 1, 0));
    assert_eq!(run(c), EMPTY);
    assert_eq!(key(c, parent, 1), 1, "0 is not no");
}

#[test]
fn a_sub_task_that_cannot_start_ends_its_parent() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let parent = parent_and_child(c, DONE);
    entry(c, SUB, 0);
    assert_eq!((run(c), listed(c)), (EMPTY, vec![]));
    assert_eq!(key(c, parent, 1), 0);
}

#[test]
fn only_commands_with_a_script_start() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    entry(c, 0x40, 4);
    entry(c, 0, 4);
    entry(c, 7, 0);
    let free = TASKS_HEADER.len(c);
    for cmd in [0, 7, 0x40] {
        assert_eq!(alloc(c, cmd), -1, "command {cmd}");
        assert_eq!(add(c, CLAN, cmd, 0, 0, 0, 0, 0, 0), -1);
    }
    assert_eq!((TASKS_HEADER.len(c), listed(c)), (free, vec![]));
    // And only while a task is free.
    for _ in 0..free {
        assert_ne!(alloc(c, KIND as i32), -1);
    }
    assert_eq!(alloc(c, KIND as i32), -1);
}

#[test]
fn a_task_is_found_by_its_kind_and_first_keys() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let a = start(c, KIND, [1, 2, 3]);
    let other = start(c, 6, [1, 2, 3]);
    let z = start(c, KIND, [1, 9, 3]);
    let with = |c: &mut Ctx, kind, n, k: [u32; 3]| find_with(c, CLAN, kind, n, [k[0], k[1], k[2], 0, 0, 0]);
    assert_eq!(with(c, KIND, 0, [0; 3]), a as i32);
    assert_eq!(with(c, KIND, 2, [1, 9, 0]), z as i32);
    assert_eq!(with(c, 6, 3, [1, 2, 3]), other as i32);
    assert_eq!(with(c, KIND, 3, [1, 2, 4]), -1);
    assert_eq!(with(c, 7, 0, [0; 3]), -1);
    assert_eq!(find_with(c, 1, KIND, 0, [0; 6]), -1, "another clan's list");
    // The original's entry: the first key in ECX, the others on the stack; EDX what the scan left.
    let found = c.with_stack(24, |c, sp| {
        c.wr32(sp + 4, 9);
        c.wr32(sp + 8, 3);
        find(c, CLAN, KIND, 3, 1)
    });
    assert_eq!(found, (z as i32, 3));
    assert_eq!(find(c, CLAN, KIND, 1, 8), (-1, 0));
    assert_eq!(find(c, CLAN, 7, 0, 0), (-1, KIND));
}

/// The steps "a building of this type of mine" and "its state is one of this list".
const HAS_BUILDING: u32 = 0x480644;
const BUILDING_STATE: u32 = 0x48068f;
/// The first list of states, as [`BUILDING_STATE`] reads it: a count, then the states.
const STATES: u32 = 0x498610;

/// Runs, for a barracks in `state`, a script that asks for the clan's barracks again and again until
/// it stands (or there is none), as the training task does. How often it went round, cut off at 1000,
/// and whether it found that there is no barracks.
fn rounds_until_the_barracks_stands(mut b: FlatBackend, state: u8) -> (u32, bool) {
    let mut ctx = b.ctx();
    let c = &mut ctx;
    crate::buildings::test_world::house(c, 4, AI, 1, 0x1414).set_state(c, state);
    c.wr32(STATES, 1);
    c.wr32(STATES + 4, 4);
    entry(c, KIND, 10);
    // Slot 1 is the type, 2 the building, 3 the rounds, 4 the number one, 5 the note.
    node(c, 10, HAS_BUILDING, &[1], 2, 0, 11, 14);
    node(c, 11, BUILDING_STATE, &[2, 0], 0, 0, DONE, 12);
    node(c, 12, ADD, &[3, 4], 3, 0, 13, GIVE_UP);
    node(c, 13, EQUAL, &[3, 0], 0, 1000, GIVE_UP, 10);
    node(c, 14, ASSIGN, &[0], 5, 1, DONE, GIVE_UP);
    let t = add(c, CLAN, KIND as i32, 1, 0, 0, 1, 0, 0) as u32;
    assert_eq!(run(c), EMPTY);
    (key(c, t, 2), key(c, t, 4) == 1)
}

#[test]
fn a_script_that_waits_for_a_building_that_is_gone_ends_with_fix_c41() {
    let town = crate::buildings::test_world::town;
    assert_eq!(rounds_until_the_barracks_stands(town(), 4), (0, false));
    assert_eq!(rounds_until_the_barracks_stands(town(), 0), (1000, false), "for ever");
    assert_eq!(rounds_until_the_barracks_stands(fixed(town()), 4), (0, false));
    assert_eq!(rounds_until_the_barracks_stands(fixed(town()), 0), (0, true));
}
