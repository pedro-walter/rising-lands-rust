//! The functions that the original reaches through an address in its data: the steps of the computer
//! clans' script ([`STEPS`]) and what a squad does at an event ([`HANDLERS`]). The addresses stay in memory
//! as they were; what one means is looked up here. `docs/re/AI.md`, "The script".

use super::{building_steps, control, resource_steps, squad_steps, steps, unit_events, war_steps, waves, zones};
use crate::ai;
use crate::port::Ctx;

/// What a step of the script gets: the address of its arguments (then the clan and the task's number:
/// [`steps::CLAN`], [`steps::TASK`]). Four steps also use what the original has in EDX and EDI at the call, the
/// addresses of the script node and of the task.
#[derive(Clone, Copy)]
pub struct StepCall {
    pub args: u32,
    pub node: u32,
    pub task: u32,
}

/// A function at the original's address `at`.
pub struct Routine<F: 'static> {
    pub at: u32,
    /// Its path in this crate.
    pub name: &'static str,
    pub run: F,
}

/// A step answers its result, -1 for "no".
pub type Step = Routine<fn(&mut Ctx, StepCall) -> u32>;
/// A handler gets the number of the squad's unit, and the other unit or building of the event.
pub type Handler = Routine<fn(&mut Ctx, u32, u32)>;

/// The rows of a table: `address module::function`, and how to call it where that is not as most are.
macro_rules! routines {
    (@run step $m:ident $f:ident) => { |ctx, c| $m::$f(ctx, c.args) };
    (@run handler $m:ident $f:ident) => { $m::$f };
    (@run $kind:ident $m:ident $f:ident $run:expr) => { $run };
    ($kind:ident; $($at:literal $m:ident::$f:ident $(=> $run:expr)?,)*) => {
        &[$(Routine {
            at: $at,
            name: concat!(stringify!($m), "::", stringify!($f)),
            run: routines!(@run $kind $m $f $($run)?),
        },)*]
    };
}

/// The 136 functions the script calls, by address.
pub static STEPS: &[Step] = routines! {
    step;
    0x46030a steps::market_state,
    0x47b6db waves::end_order => |ctx, c| {
            // No result of its own: the address of the arguments is still in EAX.
            waves::end_order(ctx, c.args);
            c.args
        },
    0x47da7a steps::wait,
    0x47f31c ai::always_one => |ctx, _| ai::always_one(ctx),
    0x47f322 steps::evict_friends => |ctx, _| steps::evict_friends(ctx),
    0x47fc58 war_steps::squad_strength,
    0x47fce9 war_steps::fill_with_soldiers,
    0x47fe4b war_steps::clan_strength,
    0x47fe9b war_steps::enemy_strength_in_zone,
    0x47fead war_steps::squad_strength_in_zone,
    0x47febf war_steps::start_battle,
    0x47fee0 war_steps::new_battle,
    0x47ff22 war_steps::end_battle,
    0x47ff34 war_steps::order_defence,
    0x47ff4d war_steps::wait_battle,
    0x47ff65 war_steps::unit_in_danger,
    0x47ffa4 war_steps::join_battle,
    0x47ffd8 building_steps::knows_building,
    0x47fffb building_steps::knows_unit,
    0x48001e building_steps::will_know_building,
    0x480064 building_steps::find_free_site,
    0x4800f1 building_steps::find_taken_site,
    0x4801a2 building_steps::free_tile_near_zone,
    0x4801d2 war_steps::building_in_zone,
    0x4802fb war_steps::find_waypoint,
    0x4804a1 war_steps::nearest_civilian,
    0x480617 building_steps::free_tile_near_site,
    0x480644 building_steps::has_building,
    0x48068f building_steps::building_state,
    0x4806db building_steps::building_type_for_unit => |ctx, c| building_steps::building_type_for_unit(ctx, c.args, c.node),
    0x4806ed building_steps::worker_minimum,
    0x480712 building_steps::worker_leaves,
    0x480731 building_steps::train_unit,
    0x480760 building_steps::occupied_building,
    0x480803 building_steps::building_tile,
    0x480816 building_steps::claim_site,
    0x480842 building_steps::release_site,
    0x480859 building_steps::town_tile,
    0x4808b4 building_steps::nearest_building,
    0x48094a building_steps::building_of_unit,
    0x480951 building_steps::building_with_room,
    0x480abd building_steps::building_needs_worker,
    0x480ace building_steps::building_at_tile,
    0x480aed building_steps::pick_target_building,
    0x480cee building_steps::trade_building,
    0x480d56 steps::building_owner,
    0x480d68 steps::pick_enemy,
    0x480d97 steps::set_alliance,
    0x480e1f steps::refuse_alliance,
    0x480e4f steps::is_allied,
    0x480e72 steps::declare_war,
    0x480ea6 steps::best_liked_clan => |ctx, c| steps::best_liked_clan(ctx, c.args, c.task),
    0x480ee2 steps::least_liked_clan => |ctx, c| steps::least_liked_clan(ctx, c.args, c.task),
    0x480f16 steps::ally_count,
    0x480fc7 building_steps::pick_free_site,
    0x481034 steps::attitude,
    0x481075 steps::alliance_count,
    0x4810aa steps::find_unallied_clan,
    0x481133 steps::unit_type,
    0x481146 steps::move_unit,
    0x481280 steps::equal,
    0x481296 steps::greater,
    0x4812ac steps::add,
    0x4812b9 steps::subtract,
    0x4812d0 steps::percent,
    0x4812f4 steps::assign,
    0x4812f7 steps::mission_number => |ctx, _| steps::mission_number(ctx),
    0x481302 steps::divide,
    0x481372 steps::unit_cost,
    0x481399 steps::building_cost,
    0x481400 steps::has_resource,
    0x481426 resource_steps::find_free_field,
    0x481738 resource_steps::storage_for_field,
    0x48179e resource_steps::storage_for_mine,
    0x4817f2 resource_steps::field_value,
    0x481806 resource_steps::field_worker_limit,
    0x48181a resource_steps::field_of_squad_step,
    0x481833 resource_steps::find_mine,
    0x4819d7 resource_steps::find_scrap,
    0x481b46 resource_steps::storage_for_scrap,
    0x481b9e resource_steps::scrap_value,
    0x481bb1 resource_steps::scrap_left,
    0x481bcf resource_steps::mine_value,
    0x481be8 resource_steps::bar_mine_tile,
    0x481c03 resource_steps::restore_mine_tile,
    0x481c28 squad_steps::new_squad,
    0x481c38 squad_steps::free_empty_squad,
    0x481c4a squad_steps::transfer_unit,
    0x481c75 squad_steps::fill_squad,
    0x481c9b squad_steps::trim_squad,
    0x481cb8 squad_steps::release_squad,
    0x481ce3 squad_steps::build,
    0x481d7e squad_steps::repair,
    0x481e07 squad_steps::enter_building,
    0x481e4f squad_steps::activate_building,
    0x481e88 squad_steps::empty_vehicle,
    0x481ece squad_steps::enter_vehicle,
    0x481f1a squad_steps::wait_squad_message,
    0x481f2e squad_steps::squad_has_unit,
    0x481f4c squad_steps::move_squad,
    0x481fb4 squad_steps::own_squad,
    0x481fc4 squad_steps::wait_dispatcher,
    0x482000 squad_steps::find_open_squad,
    0x482010 squad_steps::set_squad_limit,
    0x482020 resource_steps::harvest,
    0x482085 resource_steps::pick_field,
    0x4820e7 resource_steps::shuttle_to_field,
    0x48213c resource_steps::work_mine,
    0x48219e squad_steps::idle,
    0x4821f0 resource_steps::work_scrap,
    0x482265 resource_steps::drop_scrap,
    0x4822ab resource_steps::take_scrap,
    0x4822ed squad_steps::attack_building,
    0x48232f squad_steps::squad_empty,
    0x482354 squad_steps::travel_time,
    0x482433 squad_steps::transfer_fastest,
    0x482501 squad_steps::feed_everyone,
    0x482550 squad_steps::squad_tile,
    0x482579 squad_steps::grant_workers => |ctx, c| squad_steps::grant_workers(ctx, c.args, c.task),
    0x482610 steps::building_aborted,
    0x482630 steps::building_finished,
    0x48264a steps::building_under_way,
    0x482667 steps::building_started,
    0x482679 steps::wait_building_finished,
    0x482697 steps::wait_building_message,
    0x485d53 steps::wait_resource,
    0x485d7b resource_steps::claim_field,
    0x485dfc resource_steps::release_field,
    0x485e53 resource_steps::worker_production_on,
    0x485e66 resource_steps::worker_production_off,
    0x485e7c resource_steps::worker_production,
    0x485e98 resource_steps::claim_mine,
    0x485ec2 resource_steps::mine_of_squad,
    0x485ef3 resource_steps::field_limit_reached,
    0x485f20 resource_steps::stone_limit_reached,
    0x4897a5 steps::set_behaviour,
};

/// The functions in the tables of [`crate::layout::ai::HANDLER_TABLES`], by address.
pub static HANDLERS: &[Handler] = routines! {
    handler;
    0x4897c8 zones::empty_hook => |ctx, _, _| zones::empty_hook(ctx),
    0x4897c9 unit_events::flee_to_nearest_building => |ctx, unit, _| unit_events::flee_to_nearest_building(ctx, unit),
    0x48986f unit_events::zone_or_task_1f,
    0x489957 unit_events::zone_or_task_1e,
    0x489a0f unit_events::zone_or_task_20,
    0x489ace unit_events::squad_target_if_type,
    0x489b5a unit_events::squad_target_unit,
    0x489bc8 unit_events::squad_target_unit_copy,
    0x489c36 unit_events::squad_target_building,
    0x489ca2 unit_events::unit_retarget => |ctx, unit, _| {
            unit_events::unit_retarget(ctx, unit);
        },
    0x489d6c control::send_unit_to_tile => |ctx, unit, _| {
            control::send_unit_to_tile(ctx, unit);
        },
};

/// The routine of `table` at the original's address `at`.
fn find<F>(table: &'static [Routine<F>], at: u32) -> Option<&'static Routine<F>> {
    table.binary_search_by_key(&at, |r| r.at).ok().map(|i| &table[i])
}

/// Runs the step at `at` and answers its result; none when no step is there.
pub fn step(ctx: &mut Ctx, at: u32, call: StepCall) -> Option<u32> {
    let step = find(STEPS, at)?;
    ctx.call_by_table(at, |ctx| (step.run)(ctx, call))
}

/// Runs the handler at `at` for `unit`; none when no handler is there.
pub fn handle(ctx: &mut Ctx, at: u32, unit: u32, other: u32) -> Option<()> {
    let handler = find(HANDLERS, at)?;
    ctx.call_by_table(at, |ctx| (handler.run)(ctx, unit, other))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use crate::port::{Mem, PORTS, Port, Regs, find as port_at};

    fn port_name(p: &Port) -> &'static str {
        p.name.strip_prefix("rl_game::").unwrap()
    }

    fn check<F>(table: &[Routine<F>]) {
        assert!(table.windows(2).all(|w| w[0].at < w[1].at), "by address, each once");
        for r in table {
            let port = port_at(r.at).unwrap_or_else(|| panic!("{:#x} is no port", r.at));
            let name = if r.name.starts_with("ai::") { r.name.to_string() } else { format!("ai::{}", r.name) };
            assert_eq!(port_name(port), name, "{:#x}", r.at);
            assert_eq!(port.pop, 0, "{name} takes nothing from the stack");
        }
    }

    #[test]
    fn every_row_names_the_function_at_its_address() {
        check(STEPS);
        check(HANDLERS);
        assert_eq!((STEPS.len(), HANDLERS.len()), (136, 11));
    }

    #[test]
    fn no_function_that_looks_like_a_step_is_missing() {
        let missing: Vec<_> = PORTS
            .iter()
            .filter(|p| p.abi.starts_with("eax=args:u32") && p.name.starts_with("rl_game::ai::"))
            .filter(|p| find(STEPS, p.addr).is_none())
            .map(port_name)
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// The stack below the caller, filled before and read after `f`.
    fn stack_after(f: impl FnOnce(&mut Ctx) -> Option<u32>) -> (Option<u32>, Vec<u8>) {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let sp = ctx.sp();
        ctx.wr_bytes(sp - 0x80, &[0x77; 0x80]);
        ctx.wr32(ARGS, 9);
        ctx.wr32(ARGS + 4, 4);
        let r = f(&mut ctx);
        let mut stack = vec![0; 0x80];
        ctx.rd_bytes(sp - 0x80, &mut stack);
        assert_eq!(ctx.sp(), sp);
        (r, stack)
    }

    const ARGS: u32 = 0x60_0000;

    #[test]
    fn a_call_by_the_table_leaves_what_a_call_by_the_address_leaves() {
        let call = StepCall { args: ARGS, node: 0x51_4960, task: 0x51_2380 };
        let regs = Regs { eax: ARGS, edx: call.node, edi: call.task, ..Regs::default() };
        // `subtract`, and `end_order`, which has no result.
        for (at, want) in [(0x4812b9, 5), (0x47b6db, ARGS)] {
            let by_table = stack_after(|ctx| step(ctx, at, call));
            assert_eq!(by_table, stack_after(|ctx| Some(ctx.call(at, regs, &[]).eax)), "{at:#x}");
            assert_eq!(by_table.0, Some(want));
            assert_ne!(by_table.1, [0x77; 0x80], "the return address is written");
        }
        assert_eq!(stack_after(|ctx| step(ctx, 0x4826a4, call)), (None, vec![0x77; 0x80]), "not in the table");
        assert_eq!(stack_after(|ctx| handle(ctx, 0x4812b9, 1, 2).map(|()| 0)).0, None);
    }
}
