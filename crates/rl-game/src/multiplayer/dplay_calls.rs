//! The DirectPlay enumerations for native code: what the COM stubs in `rl-hybrid` (`dplay.rs`)
//! and the driver do, without leaving the native call. The lists come from the host service
//! (`Services::dplay`); the records the callbacks are given are allocated on the guest heap and
//! written as the stubs write them, in the same order; each callback is called with
//! [`Ctx::call`] (directly when it is a native port), its answer ignored as the stub path ignores
//! it; the records are freed in allocation order and `DP_OK` is answered.
//!
//! The stub path takes one driver step for each callback and one more to resume after the stub;
//! those steps are added to `Services::skipped_steps` (decision 2(i)), so lockstep replays keep
//! their step keys. A call that makes no callback (`EnumPlayers` with no players) takes none.
//!
//! The callbacks the game gives: `DirectPlayEnumerate`, `0x46d55c`
//! ([`name_callback`](super::session)); `EnumSessions`, `0x46d4df` ([`SESSION_CALLBACK`]);
//! `EnumPlayers`, `0x46d49c` ([`PLAYER_CALLBACK`]) and `0x46d430` ([`REMOTE_PLAYER_CALLBACK`]).
//!
//! [`SESSION_CALLBACK`]: crate::layout::multiplayer::SESSION_CALLBACK
//! [`PLAYER_CALLBACK`]: crate::layout::multiplayer::PLAYER_CALLBACK
//! [`REMOTE_PLAYER_CALLBACK`]: crate::layout::multiplayer::REMOTE_PLAYER_CALLBACK

use crate::port::{Ctx, Regs};
use rl_host::dplay::{Provider, SessionInfo};

pub const DP_OK: u32 = 0;

/// `EnumSessions`'s flag for its last callback: the enumeration timed out.
const DPESC_TIMEDOUT: u32 = 1;

/// A `DPSESSIONDESC2` (80 bytes) for the session `s` written at `at`, followed by its name.
pub fn session_desc(at: u32, s: &SessionInfo) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b[0..4].copy_from_slice(&80u32.to_le_bytes());
    b[4..8].copy_from_slice(&s.flags.to_le_bytes());
    b[8..24].copy_from_slice(&s.guid);
    b[24..40].copy_from_slice(&s.app_guid);
    b[40..44].copy_from_slice(&s.max_players.to_le_bytes());
    b[44..48].copy_from_slice(&(s.players.len() as u32).to_le_bytes());
    b[48..52].copy_from_slice(&(at + 80).to_le_bytes());
    b.extend_from_slice(s.name.as_bytes());
    b.push(0);
    b
}

/// A `DPNAME` (16 bytes) written at `at`, the short name following it.
pub fn player_name(at: u32, name: &str) -> Vec<u8> {
    let mut b = vec![0u8; 16];
    b[0..4].copy_from_slice(&16u32.to_le_bytes());
    b[8..12].copy_from_slice(&(at + 16).to_le_bytes());
    b.extend_from_slice(name.as_bytes());
    b.push(0);
    b
}

/// A provider name as the stub writes it in its 48-byte buffer: one byte per `char`, at most 47,
/// then the NUL (written separately).
pub fn provider_name(p: &Provider) -> Vec<u8> {
    p.name.chars().map(|c| c as u32 as u8).take(47).collect()
}

/// Guest heap allocation through the host (the memory may be dirty).
fn alloc(ctx: &mut Ctx, size: u32) -> u32 {
    ctx.host().heap.alloc(size)
}

/// Calls each callback in turn, frees `temps` and counts the steps the stub path would have taken.
fn run(ctx: &mut Ctx, calls: &[(u32, Vec<u32>)], temps: &[u32]) -> u32 {
    for (target, args) in calls {
        ctx.call(*target, Regs::default(), args);
        if ctx.failed().is_some() {
            return DP_OK;
        }
    }
    let host = ctx.host();
    for &t in temps {
        host.heap.free(t);
    }
    if !calls.is_empty() {
        *host.skipped_steps += calls.len() as u32 + 1;
    }
    DP_OK
}

/// `DirectPlayEnumerate(callback, context)`: `callback(guid, name, major, minor, context)` for
/// each provider.
pub fn enumerate(ctx: &mut Ctx, callback: u32, context: u32) -> u32 {
    let providers = ctx.host().dplay.providers();
    let (mut calls, mut temps) = (Vec::new(), Vec::new());
    for p in &providers {
        let guid = alloc(ctx, 16);
        ctx.host_wr_bytes(guid, &p.guid);
        let name = alloc(ctx, 48);
        let bytes = provider_name(p);
        ctx.host_wr_bytes(name, &bytes);
        ctx.host_wr_bytes(name + bytes.len() as u32, &[0]);
        temps.extend([guid, name]);
        calls.push((callback, vec![guid, name, p.major, p.minor, context]));
    }
    run(ctx, &calls, &temps)
}

/// `IDirectPlay::EnumSessions(this, desc, timeout, callback, context, flags)`: the sessions of the
/// application id at `desc + 0x18` (all when `desc` is 0), then the timed-out call:
/// `callback(desc, &timeout, 0, context)` for each and `callback(0, &timeout, DPESC_TIMEDOUT,
/// context)`.
pub fn enum_sessions(ctx: &mut Ctx, desc: u32, callback: u32, context: u32) -> u32 {
    let mut app = [0u8; 16];
    if desc != 0 {
        app.copy_from_slice(&ctx.host_bytes(desc + 24, 16));
    }
    let sessions = ctx.host().dplay.enum_sessions(app);
    let timeout = alloc(ctx, 4);
    ctx.host_wr_bytes(timeout, &0u32.to_le_bytes());
    let (mut calls, mut temps) = (Vec::new(), vec![timeout]);
    for s in &sessions {
        let buf = alloc(ctx, 80 + s.name.len() as u32 + 1);
        ctx.host_wr_bytes(buf, &session_desc(buf, s));
        temps.push(buf);
        calls.push((callback, vec![buf, timeout, 0, context]));
    }
    calls.push((callback, vec![0, timeout, DPESC_TIMEDOUT, context]));
    run(ctx, &calls, &temps)
}

/// `IDirectPlay::EnumPlayers(this, guid, callback, context, flags)`: with flags 0x80 the players
/// of the discovered session whose instance id is at `guid`, else those of our session:
/// `callback(id, 1, &dpname, 0, context)` for each.
pub fn enum_players(ctx: &mut Ctx, guid: u32, callback: u32, context: u32, flags: u32) -> u32 {
    let session = (flags & 0x80 != 0).then(|| {
        let mut g = [0u8; 16];
        if guid != 0 {
            g.copy_from_slice(&ctx.host_bytes(guid, 16));
        }
        g
    });
    let players = ctx.host().dplay.enum_players(session.as_ref());
    let (mut calls, mut temps) = (Vec::new(), Vec::new());
    for (id, name) in &players {
        let buf = alloc(ctx, 16 + name.len() as u32 + 1);
        ctx.host_wr_bytes(buf, &player_name(buf, name));
        temps.push(buf);
        calls.push((callback, vec![*id, 1, buf, 0, context]));
    }
    run(ctx, &calls, &temps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use crate::port::{Backend, Fpu, Mem, Port};
    use crate::rules::Rules;
    use rl_host::dplay::{Enumerator, Network};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Sessions 1 and 2 of application 7 (players bob, then bob and eve) and session 3 of
    /// application 8; our own session has alice.
    #[derive(Default)]
    struct Fake;

    fn session(n: u8, app: u8, players: &[(u32, &str)]) -> SessionInfo {
        SessionInfo {
            guid: [n; 16],
            app_guid: [app; 16],
            name: format!("game{n}"),
            max_players: 4,
            flags: 0x44,
            players: players.iter().map(|(i, s)| (*i, s.to_string())).collect(),
            ..Default::default()
        }
    }

    impl Network for Fake {
        fn start_discovery(&self) {}
        fn sessions(&self) -> Vec<SessionInfo> {
            vec![session(1, 7, &[(5, "bob")]), session(2, 7, &[(5, "bob"), (6, "eve")]), session(3, 8, &[])]
        }
        fn session_by_guid(&self, guid: &[u8; 16]) -> Option<SessionInfo> {
            self.sessions().into_iter().find(|s| &s.guid == guid)
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            vec![(1, "alice".into(), true)]
        }
    }

    /// What a callback saw: its address, arguments and the bytes its record pointer held.
    type Seen = Rc<RefCell<Vec<(u32, Vec<u32>, Vec<u8>)>>>;

    /// A flat backend whose guest calls are callbacks: each is recorded with `record` bytes of
    /// the pointer argument `ptr_arg`.
    struct Guest {
        flat: FlatBackend,
        seen: Seen,
        ptr_arg: usize,
        record: usize,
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
            let p = stack[self.ptr_arg];
            let mut b = vec![0u8; self.record];
            if p != 0 {
                self.flat.rd_bytes(p, &mut b);
            }
            self.seen.borrow_mut().push((addr, stack.to_vec(), b));
            regs.eax = 0;
            Ok(())
        }
        fn fpu(&self) -> Fpu {
            Fpu::default()
        }
        fn set_fpu(&mut self, _fpu: &Fpu) {}
    }

    fn guest(ptr_arg: usize, record: usize) -> Guest {
        let mut flat = FlatBackend::default();
        flat.dplay = Some(Box::new(Enumerator { net: Fake, ..Default::default() }));
        Guest { flat, seen: Rc::default(), ptr_arg, record }
    }

    fn le(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn descriptors_are_laid_out_as_directplay_has_them() {
        let d = session_desc(0x1000, &session(2, 7, &[(5, "bob"), (6, "eve")]));
        assert_eq!(d.len(), 80 + 6);
        assert_eq!((le(&d, 0), le(&d, 4), le(&d, 40), le(&d, 44), le(&d, 48)), (80, 0x44, 4, 2, 0x1050));
        assert_eq!((&d[8..24], &d[24..40]), (&[2u8; 16][..], &[7u8; 16][..]));
        assert_eq!(&d[80..], b"game2\0");
        let n = player_name(0x2000, "eve");
        assert_eq!((n.len(), le(&n, 0), le(&n, 4), le(&n, 8), le(&n, 12)), (20, 16, 0, 0x2010, 0));
        assert_eq!(&n[16..], b"eve\0");
        let p = Provider { guid: [0; 16], name: "Internet / LAN (TCP/IP)", major: 6, minor: 0 };
        assert_eq!(provider_name(&p), b"Internet / LAN (TCP/IP)");
        let long = Provider { name: "0123456789012345678901234567890123456789012345678901", ..p };
        assert_eq!(provider_name(&long).len(), 47, "the 48-byte buffer keeps its NUL");
    }

    #[test]
    fn enum_sessions_calls_back_for_each_session_then_times_out() {
        let mut g = guest(0, 86);
        let desc = 0x40_1000;
        g.flat.wr_bytes(desc + 24, &[7; 16]);
        let r = enum_sessions(&mut Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100), desc, 0x46d4df, 0xc0de);
        assert_eq!(r, DP_OK);
        let seen = g.seen.borrow();
        assert_eq!(seen.len(), 3, "two sessions of application 7, then DPESC_TIMEDOUT");
        let timeout = seen[0].1[1];
        for (i, (addr, args, rec)) in seen.iter().enumerate() {
            assert_eq!((*addr, args[1], args[3]), (0x46d4df, timeout, 0xc0de));
            if i < 2 {
                assert_eq!(args[2], 0);
                assert_eq!(rec[..44], session_desc(args[0], &session(i as u8 + 1, 7, &[]))[..44]);
                assert_eq!(le(rec, 48), args[0] + 80, "the name follows the description");
                assert_eq!(le(rec, 44), i as u32 + 1, "player count");
                assert_eq!(&rec[80..85], format!("game{}", i + 1).as_bytes());
            } else {
                assert_eq!((args[0], args[2]), (0, DPESC_TIMEDOUT));
            }
        }
        assert!(timeout < seen[0].1[0] && seen[0].1[0] < seen[1].1[0], "allocated in order");
        assert_eq!(g.flat.skipped_steps, 4, "three callbacks and the resume");
        let host = g.flat.host();
        for (_, args, _) in seen.iter() {
            assert_eq!(host.heap.size(args[0]), None, "the records are freed");
        }
        assert_eq!(host.heap.size(timeout), None);
    }

    #[test]
    fn enum_sessions_with_nothing_found_asks_for_a_host() {
        let mut g = guest(0, 0);
        g.flat.dplay = Some(Box::new(Enumerator { net: rl_host::dplay::Offline, ..Default::default() }));
        let r = enum_sessions(&mut Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100), 0, 0x46d4df, 1);
        assert_eq!(r, DP_OK);
        assert_eq!(g.seen.borrow().len(), 1, "only the timed-out callback");
        assert_eq!(g.flat.skipped_steps, 2);
    }

    #[test]
    fn enum_players_of_a_discovered_session_and_of_ours() {
        let mut g = guest(2, 24);
        let guid = 0x40_2000;
        g.flat.wr_bytes(guid, &[2; 16]);
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100);
        assert_eq!(enum_players(&mut ctx, guid, 0x46d49c, 0x50_0000, 0x80), DP_OK);
        assert_eq!(enum_players(&mut ctx, guid, 0x46d430, 0, 0), DP_OK);
        // An unknown session: no callback, no step.
        ctx.wr_bytes(guid, &[9; 16]);
        assert_eq!(enum_players(&mut ctx, guid, 0x46d49c, 0, 0x80), DP_OK);
        drop(ctx);
        let seen = g.seen.borrow();
        let got: Vec<_> =
            seen.iter().map(|(a, args, rec)| (*a, args[0], args[1], args[3], args[4], rec.clone())).collect();
        let rec = |at: u32, n: &str| {
            let mut r = player_name(at, n);
            r.resize(24, 0);
            r
        };
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], (0x46d49c, 5, 1, 0, 0x50_0000, rec(seen[0].1[2], "bob")));
        assert_eq!(got[1], (0x46d49c, 6, 1, 0, 0x50_0000, rec(seen[1].1[2], "eve")));
        assert_eq!(got[2], (0x46d430, 1, 1, 0, 0, rec(seen[2].1[2], "alice")));
        assert_eq!(g.flat.skipped_steps, 3 + 2);
    }

    #[test]
    fn enumerate_offers_the_tcpip_provider() {
        let mut g = guest(1, 48);
        let r = enumerate(&mut Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100), 0x46d55c, 0x1234);
        assert_eq!(r, DP_OK);
        let seen = g.seen.borrow();
        assert_eq!(seen.len(), 1);
        let (addr, args, name) = &seen[0];
        assert_eq!((*addr, args[2], args[3], args[4]), (0x46d55c, 6, 0, 0x1234));
        assert_eq!(&name[..24], b"Internet / LAN (TCP/IP)\0");
        let mut guid = [0u8; 16];
        g.flat.rd_bytes(args[0], &mut guid);
        assert_eq!(guid, rl_host::dplay::GUID_TCPIP);
        assert_eq!(g.flat.skipped_steps, 2);
    }

    #[test]
    fn a_failed_callback_stops_the_enumeration() {
        struct Failing(Guest);
        impl Mem for Failing {
            fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
                self.0.rd_bytes(addr, out);
            }
            fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
                self.0.wr_bytes(addr, data);
            }
        }
        impl Backend for Failing {
            fn host(&mut self) -> rl_host::Services<'_> {
                self.0.host()
            }
            fn rules(&self) -> Rules {
                Rules::default()
            }
            fn native(&self, _addr: u32) -> Option<&'static Port> {
                None
            }
            fn call_guest(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
                self.0.call_guest(addr, regs, stack)?;
                Err("yielded".into())
            }
            fn fpu(&self) -> Fpu {
                Fpu::default()
            }
            fn set_fpu(&mut self, _fpu: &Fpu) {}
        }
        let mut g = Failing(guest(0, 0));
        let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100);
        enum_sessions(&mut ctx, 0, 0x46d4df, 0);
        assert!(ctx.failed().is_some());
        drop(ctx);
        assert_eq!(g.0.seen.borrow().len(), 1, "no callback after a failed one");
    }
}
