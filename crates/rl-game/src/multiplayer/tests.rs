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

    /// The enumerations: `sessions` sessions, session `n` (id `[n; 16]`) with `n + 2` players,
    /// and 3 players in our own session.
    struct Lists {
        sessions: u8,
    }

    impl rl_host::dplay::Service for Lists {
        fn providers(&mut self) -> Vec<rl_host::dplay::Provider> {
            Vec::new()
        }
        fn enum_sessions(&mut self, _app: [u8; 16]) -> Vec<rl_host::dplay::SessionInfo> {
            (1..=self.sessions).map(|n| rl_host::dplay::SessionInfo { guid: [n; 16], ..Default::default() }).collect()
        }
        fn enum_players(&mut self, session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
            let n = session.map_or(3, |g| g[0] as u32 + 2);
            (0..n).map(|i| (i, format!("p{i}"))).collect()
        }
    }

    /// A flat backend with a fake DirectPlay object: every method call is recorded (slot and
    /// stack) and answered by `result`. The enumeration callbacks (called by
    /// [`dplay_calls`](super::super::dplay_calls), recorded by address) count the sessions and
    /// players as the guest callbacks do.
    struct Guest {
        flat: FlatBackend,
        calls: Vec<(u32, Vec<u32>)>,
        result: u32,
    }

    impl Guest {
        fn new(result: u32) -> Guest {
            Guest::with_sessions(result, 2)
        }

        fn with_sessions(result: u32, sessions: u8) -> Guest {
            let mut flat = FlatBackend::default();
            flat.dplay = Some(Box::new(Lists { sessions }));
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
            let bump = |flat: &mut FlatBackend, at: u32| flat.wr32(at, flat.rd32(at) + 1);
            match addr {
                SESSION_CALLBACK if stack[0] != 0 => bump(&mut self.flat, SESSION_COUNT.addr),
                PLAYER_CALLBACK | REMOTE_PLAYER_CALLBACK => bump(&mut self.flat, SESSION_PLAYERS.addr),
                _ => {}
            }
            let slot = if addr >= METHODS { addr - METHODS } else { addr };
            self.calls.push((slot, stack.to_vec()));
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
        // The session ids the session callback would have stored.
        g.flat.wr_bytes(SESSION_GUIDS, &[1; 16]);
        g.flat.wr_bytes(SESSION_GUIDS + 0x10, &[2; 16]);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        enum_sessions(&mut ctx, 0x50_0000, 0x50_f000);
        assert_eq!(ctx.rd32(0x50_f000), 2);
        assert_eq!((ctx.rd32(0x50_0000 + 0x80), ctx.rd32(0x50_0000 + SESSION_RECORD + 0x80)), (3, 4));
        let slots: Vec<u32> = g.calls.iter().map(|c| c.0).collect();
        let (s, p) = (SESSION_CALLBACK, PLAYER_CALLBACK);
        assert_eq!(slots, [s, s, s, p, p, p, p, p, p, p]);
        // The sessions go to `dest`; the last call is the timed-out one.
        assert_eq!((g.calls[0].1[3], g.calls[2].1[0], g.calls[2].1[2]), (0x50_0000, 0, 1));
        // The second session's players go to its own record.
        assert_eq!(g.calls[3].1[4], 0x50_0000 + 0x88);
        assert_eq!(g.calls[6].1[4], 0x50_0000 + SESSION_RECORD + 0x88);
    }

    #[test]
    fn no_session_found_stores_a_zero_count() {
        let mut g = Guest::with_sessions(0, 0);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        ctx.wr32(0x50_f000, 0xffff_ffff);
        enum_sessions(&mut ctx, 0x50_0000, 0x50_f000);
        assert_eq!(ctx.rd32(0x50_f000), 0);
        assert_eq!(g.calls.len(), 1, "only the timed-out callback");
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
    fn leaving_destroys_the_player_closes_the_session_and_clears_the_lobby() {
        let mut g = Guest::new(0);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        LOCAL_CREATED.set(&mut ctx, 1);
        SESSION_OPEN.set(&mut ctx, 1);
        LOCAL_PLAYER_ID.set(&mut ctx, 77);
        ctx.wr32(SESSION_BLOCK, 0x1234);
        ctx.wr32(OWN_SESSION_GUID, 0x99);
        REMOTE_HANDLES.set(&mut ctx, 2, 5);
        assert_eq!(super::super::session::leave(&mut ctx), 0);
        assert_eq!((LOCAL_CREATED.get(&ctx), SESSION_OPEN.get(&ctx), LOCAL_PLAYER_ID.get(&ctx)), (0, 0, 0));
        assert_eq!((ctx.rd32(SESSION_BLOCK), ctx.rd32(OWN_SESSION_GUID), REMOTE_HANDLES.get(&ctx, 2)), (0, 0, 0));
        let calls: Vec<(u32, Vec<u32>)> = g.calls.clone();
        assert_eq!(calls, vec![(0x24, vec![OBJECT, 77]), (0x10, vec![OBJECT])]);
    }

    #[test]
    fn leaving_stops_at_the_first_error() {
        let mut g = Guest::new(0x8877_0003);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        LOCAL_CREATED.set(&mut ctx, 1);
        SESSION_OPEN.set(&mut ctx, 1);
        assert_eq!(super::super::session::leave(&mut ctx), 0x8877_0003);
        assert_eq!((LOCAL_CREATED.get(&ctx), SESSION_OPEN.get(&ctx)), (1, 1));
        // Nothing to undo: no calls, just the clears.
        let mut g = Guest::new(0x8877_0003);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        assert_eq!(super::super::session::leave(&mut ctx), 0);
        assert!(g.calls.is_empty());
        // The session close failing leaves its flag.
        let mut g = Guest::new(0x8877_0004);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        SESSION_OPEN.set(&mut ctx, 1);
        assert_eq!(super::super::session::leave(&mut ctx), 0x8877_0004);
        assert_eq!(SESSION_OPEN.get(&ctx), 1);
    }

    #[test]
    fn receive_maps_errors_and_system_messages() {
        use super::super::session::receive;
        const DATA: u32 = 0x50_0000;
        for (r, want) in [(0x8877_001e, RECV_NO_DATA), (0x8877_0082, RECV_UNKNOWN), (0x8877_0abc, 0x1111)] {
            let mut g = Guest::new(r);
            let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
            assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0x1111), want);
        }
        // A player joined (from 0, type 3): id and name stored, the count grows.
        let mut g = Guest::new(0);
        g.flat.wr32(DATA, 3);
        g.flat.wr32(DATA + 8, 42);
        g.flat.wr32(DATA + 0x20, DATA + 0x300);
        g.flat.wr_bytes(DATA + 0x300, b"Ann\0");
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0), RECV_JOINED);
        assert_eq!((REMOTE_COUNT.get(&ctx), REMOTE_IDS.get(&ctx, 0), REMOTE_HANDLES.get(&ctx, 0)), (1, 42, 42));
        let mut name = [0u8; 4];
        ctx.rd_bytes(REMOTE_NAMES, &mut name);
        assert_eq!(&name, b"Ann\0");
        // Other types: host change, session lost, a player left, anything else.
        for (ty, want) in [(0x101, RECV_NEW_HOST), (0x31, RECV_LOST), (5, RECV_LEFT), (9, RECV_UNKNOWN)] {
            ctx.wr32(DATA, ty);
            ctx.wr32(DATA + 8, 42);
            assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0), want);
        }
        assert_eq!((HOSTING.get(&ctx), REMOTE_COUNT.get(&ctx)), (1, 0));
    }

    #[test]
    fn players_leaving_shift_the_rest_down() {
        use super::super::session::receive;
        const DATA: u32 = 0x50_0000;
        let mut g = Guest::new(0);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        REMOTE_COUNT.set(&mut ctx, 3);
        for i in 0..3u32 {
            REMOTE_IDS.set(&mut ctx, i, 10 + i);
            REMOTE_HANDLES.set(&mut ctx, i, 20 + i);
            ctx.wr8(REMOTE_NAMES + i * 0x40, b'a' + i as u8);
        }
        ctx.wr32(DATA, 5);
        ctx.wr32(DATA + 8, 20);
        assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0), RECV_LEFT);
        assert_eq!(REMOTE_COUNT.get(&ctx), 2);
        assert_eq!((REMOTE_IDS.get(&ctx, 0), REMOTE_HANDLES.get(&ctx, 1), ctx.rd8(REMOTE_NAMES)), (11, 22, b'b'));
        // An unknown handle changes nothing.
        ctx.wr32(DATA + 8, 99);
        assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0), RECV_LEFT);
        assert_eq!(REMOTE_COUNT.get(&ctx), 2);
    }

    #[test]
    fn joining_and_creating_a_player_call_directplay() {
        use super::super::session::{create_local_player, join};
        let mut g = Guest::new(0);
        g.flat.wr_bytes(0x50_0000 + SESSION_RECORD, b"Room\0");
        g.flat.wr_bytes(0x50_1000, b"Bob\0");
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        assert_eq!(join(&mut ctx, 0x50_0000, 1), 0);
        assert_eq!(SESSION_OPEN.get(&ctx), 1);
        let mut name = [0u8; 5];
        ctx.rd_bytes(SESSION_BLOCK, &mut name);
        assert_eq!(&name, b"Room\0");
        assert_eq!(create_local_player(&mut ctx, 0x50_1000), 0);
        assert_eq!((LOCAL_CREATED.get(&ctx), SESSION_PLAYERS.get(&ctx)), (1, 3));
        let slots: Vec<u32> = g.calls.iter().map(|c| c.0).collect();
        let r = REMOTE_PLAYER_CALLBACK;
        assert_eq!(slots, [0x60, 0x18, 0x58, r, r, r]);
        let mut g = Guest::new(0x8877_0005);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x1000);
        assert_eq!(join(&mut ctx, 0x50_0000, 0), 0x8877_0005);
        assert_eq!(create_local_player(&mut ctx, 0x50_1000), 0x8877_0005);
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

#[test]
fn the_enumeration_callbacks_store_players_and_sessions() {
    use super::session::*;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr_bytes(0x50_0100, b"Eve\0");
    ctx.wr32(0x50_0000 + 8, 0x50_0100);
    // A player of this session: id, name in the next slot, the count follows.
    assert_eq!(player_callback(&mut ctx, 77, 0x50_0000), 1);
    assert_eq!((REMOTE_IDS.get(&ctx, 0), REMOTE_HANDLES.get(&ctx, 0), REMOTE_COUNT.get(&ctx)), (77, 77, 1));
    assert_eq!(ctx.rd8(REMOTE_NAMES), b'E');
    SESSION_PLAYERS.set(&mut ctx, 3);
    assert_eq!(player_callback(&mut ctx, 78, 0x50_0000), 0);
    // A player of a listed session goes into the caller's record.
    SESSION_PLAYERS.set(&mut ctx, 1);
    assert_eq!(session_player_callback(&mut ctx, 0x50_0000, 0x51_0000), 1);
    assert_eq!(ctx.rd8(0x51_0000 + 0x40), b'E');
    // A session: not when timed out; else id, players and name are stored.
    ctx.wr32(0x52_0000 + 0x2c, 3);
    ctx.wr32(0x52_0000 + 0x30, 0x50_0100);
    ctx.wr32(0x52_0000 + 8, 0xabcd);
    assert_eq!(session_callback(&mut ctx, 0x52_0000, 1, 0x53_0000), 0);
    assert_eq!(SESSION_COUNT.get(&ctx), 0);
    assert_eq!(session_callback(&mut ctx, 0x52_0000, 0, 0x53_0000), 1);
    assert_eq!((SESSION_COUNT.get(&ctx), ctx.rd32(SESSION_GUIDS), ctx.rd32(0x53_0080)), (1, 0xabcd, 3));
    assert_eq!(ctx.rd8(0x53_0000), b'E');
    // The name list callback keeps the id and name and counts to 6.
    assert_eq!(name_callback(&mut ctx, 0x52_0000 + 8, 0x50_0100, 0x54_0000), 1);
    assert_eq!((ENUM_COUNT.get(&ctx), ctx.rd32(ENUM_GUIDS), ctx.rd8(0x54_0000)), (1, 0xabcd, b'E'));
    ENUM_COUNT.set(&mut ctx, 5);
    assert_eq!(name_callback(&mut ctx, 0x52_0000 + 8, 0x50_0100, 0x54_0000), 0);
}

#[test]
fn the_provider_list_is_filled_through_directplay_enumerate() {
    use super::session::enum_providers;
    let mut b = FlatBackend::default();
    b.dplay = Some(Box::new(rl_host::dplay::Enumerator { net: rl_host::dplay::Offline, ..Default::default() }));
    let mut ctx = b.ctx();
    ENUM_COUNT.set(&mut ctx, 3);
    ctx.wr32(0x55_0000, 0xdead);
    assert_eq!(enum_providers(&mut ctx, 0x54_0000, 0x55_0000), 0);
    assert_eq!((ENUM_COUNT.get(&ctx), ctx.rd32(0x55_0000)), (1, 1), "one provider, counted from 0");
    assert_eq!(ctx.host_bytes(0x54_0000, 24), b"Internet / LAN (TCP/IP)\0");
    let mut guid = [0u8; 16];
    ctx.rd_bytes(ENUM_GUIDS, &mut guid);
    assert_eq!(guid, rl_host::dplay::GUID_TCPIP);
    drop(ctx);
    assert_eq!(b.skipped_steps, 2, "one callback and the resume");
}
