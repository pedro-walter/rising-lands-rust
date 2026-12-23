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
    use rl_host::dplay::{DirectPlay, Message, Received, SessionInfo};
    use rl_host::heap::Heap;

    const OBJECT: u32 = 0x60_0000;

    /// What a test's DirectPlay was asked and what it answers.
    struct Service {
        /// How many sessions are found: session `n` (id `[n; 16]`) has `n + 2` players, and ours 3.
        sessions: u8,
        /// The method calls (the enumerations left out) and their dword arguments after the object.
        calls: Vec<(&'static str, Vec<u32>)>,
        /// What every method answers.
        result: u32,
        /// What `Receive` hands over when it works.
        message: Message,
        /// The bytes last sent.
        sent: Vec<u8>,
        made: Vec<String>,
    }

    impl Service {
        fn call(&mut self, method: &'static str, object: u32, args: &[u32]) -> u32 {
            assert_eq!(object, OBJECT);
            self.calls.push((method, args.to_vec()));
            self.result
        }
    }

    impl DirectPlay for &mut Service {
        fn create(&mut self, _heap: &mut Heap) -> (u32, u32) {
            self.calls.push(("DirectPlayCreate", vec![]));
            (if self.result == 1 { 1 } else { 0 }, OBJECT)
        }
        fn providers(&mut self) -> Vec<rl_host::dplay::Provider> {
            Vec::new()
        }
        fn query_interface(&mut self, _heap: &mut Heap, object: u32) -> (u32, u32) {
            let r = self.call("QueryInterface", object, &[]);
            (r, if r == 0 { OBJECT + 0x10 } else { 0 })
        }
        fn release(&mut self, object: u32) -> u32 {
            self.call("Release", object, &[])
        }
        fn enum_sessions(&mut self, _object: u32, _app: [u8; 16]) -> Vec<SessionInfo> {
            (1..=self.sessions).map(|n| SessionInfo { guid: [n; 16], ..Default::default() }).collect()
        }
        fn enum_players(&mut self, _object: u32, session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
            let n = session.map_or(3, |g| g[0] as u32 + 2);
            (0..n).map(|i| (i, format!("p{i}"))).collect()
        }
        fn open(&mut self, object: u32, session: SessionInfo, flags: u32) -> u32 {
            self.made.push(session.name);
            self.call("Open", object, &[flags, session.max_players, session.flags, session.guid[0] as u32])
        }
        fn close(&mut self, object: u32) -> u32 {
            self.call("Close", object, &[])
        }
        fn create_player(&mut self, object: u32, name: &str) -> (u32, u32) {
            self.made.push(name.into());
            (self.call("CreatePlayer", object, &[]), 9)
        }
        fn destroy_player(&mut self, object: u32, id: u32) -> u32 {
            self.call("DestroyPlayer", object, &[id])
        }
        fn get_session_desc(&mut self, object: u32, buffer: u32, size: u32) -> (u32, u32, Vec<u8>) {
            let desc = rl_host::dplay::session_desc(buffer, &SessionInfo { guid: [8; 16], ..Default::default() });
            (self.call("GetSessionDesc", object, &[size]), desc.len() as u32, desc)
        }
        fn send(&mut self, object: u32, from: u32, to: u32, flags: u32, data: &[u8]) -> u32 {
            self.sent = data.to_vec();
            self.call("Send", object, &[from, to, flags])
        }
        fn receive(&mut self, object: u32, flags: u32, _buffer: u32, size: u32) -> Received {
            let result = self.call("Receive", object, &[flags, size]);
            let message = (result == 0).then(|| self.message.clone());
            Received { result, size: message.as_ref().map(|m| m.data.len() as u32), message }
        }
    }

    /// A flat backend with a fake DirectPlay. The enumeration callbacks (called by
    /// [`dplay_calls`](super::super::dplay_calls), recorded by address) count the sessions and
    /// players as the guest callbacks do.
    struct Guest {
        flat: FlatBackend,
        dplay: Service,
        callbacks: Vec<(u32, Vec<u32>)>,
    }

    impl Guest {
        fn new(result: u32) -> Guest {
            Guest::with_sessions(result, 2)
        }

        fn with_sessions(result: u32, sessions: u8) -> Guest {
            let mut flat = FlatBackend::default();
            flat.wr32(DPLAY_OBJECT.addr, OBJECT);
            let (calls, sent, made) = (vec![], vec![], vec![]);
            let dplay = Service { sessions, calls, result, message: Message::default(), sent, made };
            Guest { flat, dplay, callbacks: vec![] }
        }

        fn ctx(&mut self) -> Ctx<'_> {
            Ctx::new(self, rl_mem::STACK_TOP - 0x1000)
        }

        fn methods(&self) -> Vec<&'static str> {
            self.dplay.calls.iter().map(|c| c.0).collect()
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
            rl_host::Services { dplay: Box::new(&mut self.dplay), ..self.flat.host() }
        }
        fn state(&self) -> &crate::bridge::State {
            self.flat.state()
        }
        fn state_mut(&mut self) -> &mut crate::bridge::State {
            self.flat.state_mut()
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
            self.callbacks.push((addr, stack.to_vec()));
            regs.eax = 0;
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
    fn choosing_a_provider_makes_the_directplay_object() {
        use super::super::session::create_object;
        let choose = |result: u32, object: u32, count: u32, index: u32| {
            let mut g = Guest::new(result);
            g.flat.wr32(DPLAY_OBJECT.addr, object);
            g.flat.wr32(ENUM_COUNT.addr, count);
            let r = create_object(&mut g.ctx(), index);
            let state = [DPLAY_OBJECT.addr, PROVIDER.addr, REMOTE_HANDLES.addr + 0x10].map(|a| g.flat.rd32(a));
            (r, state, g.methods())
        };
        let all = vec!["DirectPlayCreate", "QueryInterface", "Release"];
        assert_eq!(choose(0, 0, 2, 1), (0, [OBJECT + 0x10, 1, 1], all));
        // No such provider (the index is signed), or an object already: no call.
        for (object, count, index) in [(0, 2, 2), (0, 2, u32::MAX), (0, 0, 0), (5, 2, 1)] {
            assert_eq!(choose(0, object, count, index), (NO_SESSION, [object, 0, 0], vec![]));
        }
        // DirectPlay's own errors are answered; the first object is kept when it has no such interface.
        assert_eq!(choose(1, 0, 2, 1), (1, [0, 0, 0], vec!["DirectPlayCreate"]));
        assert_eq!(choose(2, 0, 2, 1), (2, [0, 0, 0], vec!["DirectPlayCreate", "QueryInterface"]));
    }

    #[test]
    fn sending_goes_to_the_handle_of_the_player() {
        let mut g = Guest::new(0);
        g.flat.wr_bytes(0x50_0000, b"hello");
        let mut ctx = g.ctx();
        LOCAL_PLAYER_ID.set(&mut ctx, 20);
        REMOTE_COUNT.set(&mut ctx, 2);
        for i in 0..2 {
            REMOTE_IDS.set(&mut ctx, i, 10 + i);
            REMOTE_HANDLES.set(&mut ctx, i, 20 + i);
        }
        for id in [11, 0, 99] {
            send(&mut ctx, id, 0x50_0000, 5);
        }
        drop(ctx);
        let to = |h: u32| ("Send", vec![20, h, 1]);
        assert_eq!(g.dplay.calls, [to(21), to(0), to(0)]);
        assert_eq!(g.dplay.sent, b"hello");
    }

    #[test]
    fn releasing_leaves_the_session_first() {
        let mut g = Guest::new(0);
        let mut ctx = g.ctx();
        SESSION_OPEN.set(&mut ctx, 1);
        REMOTE_HANDLES.set(&mut ctx, 4, 1);
        super::super::session::release(&mut ctx);
        assert_eq!((DPLAY_OBJECT.get(&ctx), REMOTE_HANDLES.get(&ctx, 4)), (0, 0));
        super::super::session::release(&mut ctx);
        drop(ctx);
        assert_eq!(g.methods(), ["Close", "Release"]);
    }

    #[test]
    fn enumerating_counts_the_players_of_each_session() {
        let mut g = Guest::new(0);
        // The session ids the session callback would have stored.
        g.flat.wr_bytes(SESSION_GUIDS, &[1; 16]);
        g.flat.wr_bytes(SESSION_GUIDS + 0x10, &[2; 16]);
        let mut ctx = g.ctx();
        enum_sessions(&mut ctx, 0x50_0000, 0x50_f000);
        assert_eq!(ctx.rd32(0x50_f000), 2);
        assert_eq!((ctx.rd32(0x50_0000 + 0x80), ctx.rd32(0x50_0000 + SESSION_RECORD + 0x80)), (3, 4));
        let slots: Vec<u32> = g.callbacks.iter().map(|c| c.0).collect();
        let (s, p) = (SESSION_CALLBACK, PLAYER_CALLBACK);
        assert_eq!(slots, [s, s, s, p, p, p, p, p, p, p]);
        // The sessions go to `dest`; the last call is the timed-out one.
        assert_eq!((g.callbacks[0].1[3], g.callbacks[2].1[0], g.callbacks[2].1[2]), (0x50_0000, 0, 1));
        // The second session's players go to its own record.
        assert_eq!(g.callbacks[3].1[4], 0x50_0000 + 0x88);
        assert_eq!(g.callbacks[6].1[4], 0x50_0000 + SESSION_RECORD + 0x88);
    }

    #[test]
    fn no_session_found_stores_a_zero_count() {
        let mut g = Guest::with_sessions(0, 0);
        let mut ctx = g.ctx();
        ctx.wr32(0x50_f000, 0xffff_ffff);
        enum_sessions(&mut ctx, 0x50_0000, 0x50_f000);
        assert_eq!(ctx.rd32(0x50_f000), 0);
        assert_eq!(g.callbacks.len(), 1, "only the timed-out callback");
    }

    #[test]
    fn opening_a_session_records_its_name_and_marks_it_hosted() {
        let mut g = Guest::new(0);
        g.flat.wr_bytes(0x50_0100, b"Game\0");
        let mut ctx = g.ctx();
        assert_eq!(open_session(&mut ctx, 0x50_0100), 0);
        assert_eq!((HOSTING.get(&ctx), REMOTE_HANDLES.get(&ctx, 5)), (1, 1));
        let mut name = [0u8; 5];
        ctx.rd_bytes(SESSION_BLOCK, &mut name);
        assert_eq!(&name, b"Game\0");
        assert_eq!(g.dplay.calls, [("Open", vec![2, 4, 0x44, 0])]);
        assert_eq!(g.dplay.made, ["Game"]);
    }

    #[test]
    fn leaving_destroys_the_player_closes_the_session_and_clears_the_lobby() {
        let mut g = Guest::new(0);
        let mut ctx = g.ctx();
        LOCAL_CREATED.set(&mut ctx, 1);
        SESSION_OPEN.set(&mut ctx, 1);
        LOCAL_PLAYER_ID.set(&mut ctx, 77);
        ctx.wr32(SESSION_BLOCK, 0x1234);
        ctx.wr32(OWN_SESSION_GUID, 0x99);
        REMOTE_HANDLES.set(&mut ctx, 2, 5);
        assert_eq!(super::super::session::leave(&mut ctx), 0);
        assert_eq!((LOCAL_CREATED.get(&ctx), SESSION_OPEN.get(&ctx), LOCAL_PLAYER_ID.get(&ctx)), (0, 0, 0));
        assert_eq!((ctx.rd32(SESSION_BLOCK), ctx.rd32(OWN_SESSION_GUID), REMOTE_HANDLES.get(&ctx, 2)), (0, 0, 0));
        assert_eq!(g.dplay.calls, [("DestroyPlayer", vec![77]), ("Close", vec![])]);
    }

    #[test]
    fn leaving_stops_at_the_first_error() {
        let mut g = Guest::new(0x8877_0003);
        let mut ctx = g.ctx();
        LOCAL_CREATED.set(&mut ctx, 1);
        SESSION_OPEN.set(&mut ctx, 1);
        assert_eq!(super::super::session::leave(&mut ctx), 0x8877_0003);
        assert_eq!((LOCAL_CREATED.get(&ctx), SESSION_OPEN.get(&ctx)), (1, 1));
        // Nothing to undo: no calls, just the clears.
        let mut g = Guest::new(0x8877_0003);
        let mut ctx = g.ctx();
        assert_eq!(super::super::session::leave(&mut ctx), 0);
        assert!(g.dplay.calls.is_empty());
        // The session close failing leaves its flag.
        let mut g = Guest::new(0x8877_0004);
        let mut ctx = g.ctx();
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
            let mut ctx = g.ctx();
            assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0x1111), want);
        }
        // A buffer too small: the size the message needs is stored.
        assert_eq!(rl_host::dplay::DPERR_BUFFERTOOSMALL, 0x8877_001e);
        let mut g = Guest::new(0);
        let mut take = |m: Message| {
            g.dplay.message = m;
            let r = receive(&mut g.ctx(), DATA, DATA + 0x100, DATA + 0x200, 0);
            let state = [REMOTE_COUNT.addr, REMOTE_IDS.addr, REMOTE_HANDLES.addr, HOSTING.addr].map(|a| g.flat.rd32(a));
            (r, state, g.flat.rd32(DATA + 0x100), g.flat.rd32(DATA + 0x200))
        };
        // A player joined: id and name stored, the count grows. The pointer is the service's to fill.
        let mut joined = Message::player_joined(42, "Ann", 1);
        joined.data[32..36].copy_from_slice(&(DATA + 48).to_le_bytes());
        assert_eq!(take(joined), (RECV_JOINED, [1, 42, 42, 0], 52, 0));
        // Its message; then one of a player nobody knows, which has id 0.
        let data = vec![1, 2, 3, 4];
        assert_eq!(take(Message { from: 42, to: 1, data: data.clone() }), (0, [1, 42, 42, 0], 4, 42));
        assert_eq!(take(Message { from: 43, to: 1, data }), (1, [1, 42, 42, 0], 4, 0));
        // Host change, session lost, the player left, anything else.
        assert_eq!(take(Message::now_host()).0, RECV_NEW_HOST);
        assert_eq!(take(Message::session_lost()).0, RECV_LOST);
        assert_eq!(take(Message::player_left(42)).0, RECV_LEFT);
        let (r, state, ..) = take(Message { data: vec![9, 0, 0, 0], ..Default::default() });
        assert_eq!((r, state[0], state[3]), (RECV_UNKNOWN, 0, 1));
        assert_eq!(g.flat.rd8(REMOTE_NAMES), b'A');
    }

    #[test]
    fn players_leaving_shift_the_rest_down() {
        use super::super::session::receive;
        const DATA: u32 = 0x50_0000;
        let mut g = Guest::new(0);
        let mut ctx = g.ctx();
        REMOTE_COUNT.set(&mut ctx, 3);
        for i in 0..3u32 {
            REMOTE_IDS.set(&mut ctx, i, 10 + i);
            REMOTE_HANDLES.set(&mut ctx, i, 20 + i);
            ctx.wr8(REMOTE_NAMES + i * 0x40, b'a' + i as u8);
        }
        drop(ctx);
        g.dplay.message = Message::player_left(20);
        let mut ctx = g.ctx();
        assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0), RECV_LEFT);
        assert_eq!(REMOTE_COUNT.get(&ctx), 2);
        assert_eq!((REMOTE_IDS.get(&ctx, 0), REMOTE_HANDLES.get(&ctx, 1), ctx.rd8(REMOTE_NAMES)), (11, 22, b'b'));
        // An unknown handle changes nothing.
        drop(ctx);
        g.dplay.message = Message::player_left(99);
        let mut ctx = g.ctx();
        assert_eq!(receive(&mut ctx, DATA, DATA + 0x100, DATA + 0x200, 0), RECV_LEFT);
        assert_eq!(REMOTE_COUNT.get(&ctx), 2);
    }

    #[test]
    fn joining_and_creating_a_player_call_directplay() {
        use super::super::session::{create_local_player, join};
        let mut g = Guest::new(0);
        g.flat.wr_bytes(0x50_0000 + SESSION_RECORD, b"Room\0");
        g.flat.wr_bytes(0x50_1000, b"Bob\0");
        let mut ctx = g.ctx();
        assert_eq!(join(&mut ctx, 0x50_0000, 1), 0);
        assert_eq!(SESSION_OPEN.get(&ctx), 1);
        let mut name = [0u8; 5];
        ctx.rd_bytes(SESSION_BLOCK, &mut name);
        assert_eq!(&name, b"Room\0");
        assert_eq!(create_local_player(&mut ctx, 0x50_1000), 0);
        assert_eq!((LOCAL_CREATED.get(&ctx), SESSION_PLAYERS.get(&ctx)), (1, 3));
        assert_eq!(LOCAL_PLAYER_ID.get(&ctx), 9);
        assert_eq!((ctx.rd32(OWN_SESSION_GUID), REMOTE_COUNT.get(&ctx)), (0x0808_0808, 0));
        drop(ctx);
        assert_eq!(g.methods(), ["Open", "CreatePlayer", "GetSessionDesc"]);
        assert_eq!((g.dplay.calls[0].1[0], g.dplay.calls[2].1[0]), (1, 0xd4));
        assert_eq!(g.dplay.made, ["", "Bob"]);
        let callbacks: Vec<u32> = g.callbacks.iter().map(|c| c.0).collect();
        assert_eq!(callbacks, [REMOTE_PLAYER_CALLBACK; 3]);
        let mut g = Guest::new(0x8877_0005);
        let mut ctx = g.ctx();
        assert_eq!(join(&mut ctx, 0x50_0000, 0), 0x8877_0005);
        assert_eq!(create_local_player(&mut ctx, 0x50_1000), 0x8877_0005);
    }

    #[test]
    fn a_failing_open_answers_the_error() {
        let mut g = Guest::new(0x8877_0002);
        let mut ctx = g.ctx();
        assert_eq!(open_session(&mut ctx, 0x50_0100), 0x8877_0002);
        assert_eq!(HOSTING.get(&ctx), 0);
    }
}

#[test]
fn the_lobby_lists_draw_without_touching_empty_lists() {
    // no-assert: the lists draw text, and no font is loaded in synthetic memory; this runs their loops
    // over blank strings for arithmetic panics in debug builds.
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
