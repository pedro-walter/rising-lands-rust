use super::*;
use crate::layout::players::PLAYERS_PTR;
use crate::port::testing::FlatBackend;

const PLAYERS: u32 = 0x40_6000;

fn clans(ctx: &mut Ctx, humans: &[(u32, u32)]) {
    PLAYERS_PTR.set(ctx, PLAYERS);
    for &(clan, id) in humans {
        let p = player(ctx, clan);
        p.set_controller(ctx, CONTROLLER_HUMAN);
        p.set_net_id(ctx, id);
    }
}

#[test]
fn clans_are_found_by_player_id() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clans(&mut ctx, &[(1, 0x77), (3, 0x99)]);
    assert_eq!(clan_of_net_id(&mut ctx, 0x77), 1);
    assert_eq!(clan_of_net_id(&mut ctx, 0x99), 3);
    assert_eq!(clan_of_net_id(&mut ctx, 0x1234), 0x12ff);
}

#[test]
fn the_first_free_human_is_not_in_the_lobby_list() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clans(&mut ctx, &[(0, 0x10), (2, 0x20)]);
    assert_eq!(first_free_human(&mut ctx), 0, "an empty list leaves clan 0 free");
    LOBBY_COUNT.set(&mut ctx, 1);
    LOBBY_IDS.set(&mut ctx, 0, 0x10);
    assert_eq!(first_free_human(&mut ctx), 2);
    LOBBY_IDS.set(&mut ctx, 0, 0x20);
    assert_eq!(first_free_human(&mut ctx), 0);
    LOBBY_COUNT.set(&mut ctx, 2);
    LOBBY_IDS.set(&mut ctx, 1, 0x10);
    assert_eq!(first_free_human(&mut ctx), 0xff);
}

#[test]
fn remote_players_are_looked_up_by_id_and_handle() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert_eq!(no_error(&mut ctx), 0);
    assert_eq!(copy_session(&mut ctx, 0x40_8000), NO_SESSION);
    REMOTE_COUNT.set(&mut ctx, 2);
    REMOTE_IDS.set(&mut ctx, 0, 5);
    REMOTE_IDS.set(&mut ctx, 1, 6);
    REMOTE_HANDLES.set(&mut ctx, 0, 50);
    REMOTE_HANDLES.set(&mut ctx, 1, 60);
    LOCAL_PLAYER_ID.set(&mut ctx, 60);
    assert_eq!(local_remote_id(&mut ctx), 6);
    LOCAL_PLAYER_ID.set(&mut ctx, 61);
    assert_eq!(local_remote_id(&mut ctx), 0);
    ctx.wr32(SESSION_BLOCK, 0xdead_beef);
    ctx.wr32(SESSION_BLOCK + 0x6a * 4 - 4, 7);
    assert_eq!(copy_session(&mut ctx, 0x40_8000), 0);
    assert_eq!((ctx.rd32(0x40_8000), ctx.rd32(0x40_8000 + 0x6a * 4 - 4)), (0xdead_beef, 7));
}

#[test]
fn the_cursor_stays_inside_its_limit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    LIST_LIMIT.set(&mut ctx, 3);
    for want in [1, 2, 2] {
        move_cursor(&mut ctx, 1);
        assert_eq!(LIST_CURSOR.get(&ctx), want);
    }
    for want in [1, 0, 0] {
        move_cursor(&mut ctx, 0xff);
        assert_eq!(LIST_CURSOR.get(&ctx), want);
    }
    move_cursor(&mut ctx, 7);
    assert_eq!(LIST_CURSOR.get(&ctx), 0);
}

mod directplay {
    use super::*;
    use crate::port::{Backend, Fpu, Port, Regs};
    use crate::rules::Rules;

    const OBJECT: u32 = 0x60_0000;
    const VTABLE: u32 = 0x60_1000;
    const METHODS: u32 = 0x70_0000;

    /// A flat backend with a fake DirectPlay object: every method call is recorded (slot and
    /// stack) and answered by `result`; `EnumSessions` leaves 2 sessions and `EnumPlayers` 3
    /// players, as the guest callbacks would.
    struct Guest {
        flat: FlatBackend,
        calls: Vec<(u32, Vec<u32>)>,
        result: u32,
    }

    impl Guest {
        fn new(result: u32) -> Guest {
            let mut flat = FlatBackend::default();
            flat.wr32(OBJECT, VTABLE);
            for slot in (0..0x90).step_by(4) {
                flat.wr32(VTABLE + slot, METHODS + slot);
            }
            flat.wr32(DPLAY_OBJECT.addr, OBJECT);
            Guest { flat, calls: vec![], result }
        }
    }

    impl Mem for Guest {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.flat.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.flat.wr_bytes(addr, data);
        }
    }

    impl Backend for Guest {
        fn host(&mut self) -> rl_host::Services<'_> {
            self.flat.host()
        }
        fn rules(&self) -> Rules {
            Rules::default()
        }
        fn native(&self, _addr: u32) -> Option<&'static Port> {
            None
        }
        fn call_guest(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
            let slot = addr - METHODS;
            self.calls.push((slot, stack.to_vec()));
            match slot {
                0x34 => self.flat.wr32(SESSION_COUNT.addr, 2),
                0x30 => self.flat.wr32(SESSION_PLAYERS.addr, 3),
                _ => {}
            }
            regs.eax = self.result;
            Ok(())
        }
        fn fpu(&self) -> Fpu {
            self.flat.fpu()
        }
        fn set_fpu(&mut self, fpu: &Fpu) {
            self.flat.set_fpu(fpu);
        }
    }

    #[test]
    fn enumerating_counts_the_players_of_each_session() {
        let mut g = Guest::new(0);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        enum_sessions(&mut ctx, 0x50_0000, 0x50_f000);
        assert_eq!(ctx.rd32(0x50_f000), 2);
        assert_eq!((ctx.rd32(0x50_0000 + 0x80), ctx.rd32(0x50_0000 + SESSION_RECORD + 0x80)), (3, 3));
        let slots: Vec<u32> = g.calls.iter().map(|c| c.0).collect();
        assert_eq!(slots, [0x34, 0x30, 0x30]);
        // The second session is enumerated with its own id and record.
        assert_eq!(g.calls[2].1[1], SESSION_GUIDS + 0x10);
        assert_eq!(g.calls[2].1[3], 0x50_0000 + SESSION_RECORD + 0x88);
    }

    #[test]
    fn a_failing_enumeration_leaves_the_count_alone() {
        let mut g = Guest::new(0x8877_0001);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        enum_sessions(&mut ctx, 0x50_0000, 0x50_f000);
        assert_eq!(ctx.rd32(0x50_f000), 0);
        assert_eq!(g.calls.len(), 1);
    }

    #[test]
    fn opening_a_session_records_its_name_and_marks_it_hosted() {
        let mut g = Guest::new(0);
        g.flat.wr_bytes(0x50_0100, b"Game\0");
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        assert_eq!(open_session(&mut ctx, 0x50_0100), 0);
        assert_eq!((HOSTING.get(&ctx), REMOTE_HANDLES.get(&ctx, 5)), (1, 1));
        let mut name = [0u8; 5];
        ctx.rd_bytes(SESSION_BLOCK, &mut name);
        assert_eq!(&name, b"Game\0");
        assert_eq!(g.calls[0].0, 0x60);
        assert_eq!(g.calls[0].1[2], 2);
    }

    #[test]
    fn a_failing_open_answers_the_error() {
        let mut g = Guest::new(0x8877_0002);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        assert_eq!(open_session(&mut ctx, 0x50_0100), 0x8877_0002);
        assert_eq!(HOSTING.get(&ctx), 0);
    }
}

#[test]
fn the_lobby_lists_draw_without_touching_empty_lists() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // An empty list draws nothing, not even its title.
    draw_list(&mut ctx);
    // Two entries with empty texts and the cursor list over a limit of 2 and the name panel
    // of two players run their loops over blank strings.
    LIST_COUNT.set(&mut ctx, 2);
    ctx.wr32(LIST_TEXTS, 0x50_0000);
    ctx.wr32(LIST_TEXTS + 4, 0x50_0000);
    LIST_TITLE.set(&mut ctx, 0x50_0000);
    draw_list(&mut ctx);
    LIST_CURSOR.set(&mut ctx, 1);
    LIST_LIMIT.set(&mut ctx, 2);
    draw_cursor_list(&mut ctx);
    LOBBY_COUNT.set(&mut ctx, 2);
    PANEL_BACKING.set(&mut ctx, 0x51_0000);
    draw_lobby_names(&mut ctx);
}
