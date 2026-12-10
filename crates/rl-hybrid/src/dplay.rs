//! The guest's side of DirectPlay: what its `IDirectPlay` stubs and imports do, over the host
//! service ported code calls directly ([`rl_host::dplay`]).

use crate::machine::*;
use rl_host::dplay::{DP_OK, DPERR_GENERIC, DirectPlay, Host, SessionInfo, player_name, session_desc};

fn service<'a>(uc: &'a mut Uc) -> Host<'a, GuestRam<'a>> {
    uc.get_data_mut().dplay().0
}

fn read_guid(uc: &Uc, p: u32) -> [u8; 16] {
    let mut g = [0u8; 16];
    if p != 0 {
        g.copy_from_slice(&rd_bytes(uc, p, 16));
    }
    g
}

/// `DirectPlayCreate(lpGUID, lplpDP, pUnk)`.
pub fn create(uc: &mut Uc, out: u32) -> u32 {
    let (mut dp, heap) = uc.get_data_mut().dplay();
    let (r, o) = dp.create(heap);
    wr32(uc, out, o);
    r
}

/// `DirectPlayEnumerate(cb, ctx)`: one provider, TCP/IP.
pub fn enumerate(uc: &mut Uc, cb: u32, ctx: u32, resume: u32) -> Option<u32> {
    let mut calls = Vec::new();
    let mut temps = Vec::new();
    for p in service(uc).providers() {
        let guid = uc.get_data_mut().alloc(16);
        wr_bytes(uc, guid, &p.guid);
        let name = uc.get_data_mut().alloc(48);
        wr_cstr(uc, name, p.name, 48);
        temps.extend([guid, name]);
        calls.push((cb, vec![guid, name, p.major, p.minor, ctx]));
    }
    let (target, args) = calls.remove(0);
    stop_with(uc, Action::Call { target, args, resume, set_eax: Some(DP_OK), rest: calls, temps });
    None
}

/// Methods of the DirectPlay interface. `resume` is the stub address (for guest callbacks).
pub fn call_method(uc: &mut Uc, name: &str, a: &[u32; 14], resume: u32) -> Option<u32> {
    let this = a[0];
    Some(match name {
        "QueryInterface" => {
            let (mut dp, heap) = uc.get_data_mut().dplay();
            let (r, o) = dp.query_interface(heap, this);
            wr32(uc, a[2], o);
            r
        }
        "Release" => service(uc).release(this),
        "Close" => service(uc).close(this),
        "CreatePlayer" => {
            // (this, &id, DPNAME*, event, data, size, flags)
            let short = if a[2] != 0 { rd32(uc, a[2] + 8) } else { 0 };
            let player_name = rd_cstr(uc, short);
            let (r, id) = service(uc).create_player(this, &player_name);
            if r == DP_OK {
                wr32(uc, a[1], id);
            }
            r
        }
        "DestroyPlayer" => service(uc).destroy_player(this, a[1]),
        "EnumSessions" => {
            // (this, DPSESSIONDESC2*, timeout, cb, ctx, flags)
            let app = read_guid(uc, if a[1] != 0 { a[1] + 24 } else { 0 });
            let sessions = service(uc).enum_sessions(this, app);
            let timeout = uc.get_data_mut().alloc(4);
            wr32(uc, timeout, 0);
            let mut calls = Vec::new();
            let mut temps = vec![timeout];
            for s in &sessions {
                let buf = uc.get_data_mut().alloc(80 + s.name.len() as u32 + 1);
                wr_bytes(uc, buf, &session_desc(buf, s));
                temps.push(buf);
                calls.push((a[3], vec![buf, timeout, 0, a[4]]));
            }
            // Final call with DPESC_TIMEDOUT.
            calls.push((a[3], vec![0, timeout, 1, a[4]]));
            let (target, args) = calls.remove(0);
            stop_with(uc, Action::Call { target, args, resume, set_eax: Some(DP_OK), rest: calls, temps });
            return None;
        }
        "EnumPlayers" => {
            // (this, guid, cb, ctx, flags); flags & 0x80: players of another (discovered) session.
            let session = (a[4] & 0x80 != 0).then(|| read_guid(uc, a[1]));
            let players = service(uc).enum_players(this, session.as_ref());
            if players.is_empty() {
                return Some(DP_OK);
            }
            let mut calls = Vec::new();
            let mut temps = Vec::new();
            for (id, name) in players {
                let buf = uc.get_data_mut().alloc(16 + name.len() as u32 + 1);
                wr_bytes(uc, buf, &player_name(buf, &name));
                temps.push(buf);
                calls.push((a[2], vec![id, 1, buf, 0, a[3]]));
            }
            let (target, args) = calls.remove(0);
            stop_with(uc, Action::Call { target, args, resume, set_eax: Some(DP_OK), rest: calls, temps });
            return None;
        }
        "GetSessionDesc" => {
            // (this, buf, &size)
            let have = rd32(uc, a[2]);
            let (r, need, desc) = service(uc).get_session_desc(this, a[1], have);
            wr32(uc, a[2], need);
            wr_bytes(uc, a[1], &desc);
            r
        }
        "Open" => {
            // (this, DPSESSIONDESC2*, flags): DPOPEN_JOIN = 1, DPOPEN_CREATE = 2
            let sd = a[1];
            let session = SessionInfo {
                guid: read_guid(uc, sd + 8),
                app_guid: read_guid(uc, sd + 24),
                name: rd_cstr(uc, rd32(uc, sd + 48)),
                max_players: rd32(uc, sd + 40),
                flags: rd32(uc, sd + 4),
                ..Default::default()
            };
            service(uc).open(this, session, a[2])
        }
        "Receive" => {
            // (this, &from, &to, flags, data, &size)
            let have = rd32(uc, a[5]);
            let got = service(uc).receive(this, a[3], a[4], have);
            if let Some(n) = got.size {
                wr32(uc, a[5], n);
            }
            if let Some(m) = got.message {
                wr_bytes(uc, a[4], &m.data);
                wr32(uc, a[1], m.from);
                wr32(uc, a[2], m.to);
            }
            got.result
        }
        "Send" => {
            // (this, from, to, flags, data, size)
            let data = rd_bytes(uc, a[4], a[5] as usize);
            service(uc).send(this, a[1], a[2], a[3], &data)
        }
        "GetCaps" => {
            // DPCAPS: size, flags, timeout, maxbuffersize, maxqueuesize, maxplayers, hundredbaud, latency...
            let size = rd32(uc, a[1]);
            if size >= 40 {
                wr32(uc, a[1] + 4, 0x0000_0001);
                wr32(uc, a[1] + 8, 500);
                wr32(uc, a[1] + 12, 1000);
                wr32(uc, a[1] + 20, 4);
                wr32(uc, a[1] + 24, 10000);
                wr32(uc, a[1] + 28, 1);
            }
            DP_OK
        }
        "GetMessageCount" => {
            let n = service(uc).message_count();
            wr32(uc, a[2], n);
            DP_OK
        }
        "InitializeConnection"
        | "SetSessionDesc"
        | "SetPlayerName"
        | "SetPlayerData"
        | "EnableNewPlayers"
        | "Initialize" => DP_OK,
        _ => {
            eprintln!("[dplay] unimplemented IDirectPlay::{name}({:#x}, {:#x}, {:#x}, {:#x})", a[0], a[1], a[2], a[3]);
            DPERR_GENERIC
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::testing::com_uc;
    use rl_host::dplay::Message;

    fn call(uc: &mut Uc, name: &str, a: &[u32]) -> Option<u32> {
        let mut args = [0u32; 14];
        args[1..1 + a.len()].copy_from_slice(a);
        call_method(uc, name, &args, 0x7f00_0100)
    }

    fn scratch(uc: &mut Uc, n: u32) -> u32 {
        zeroed_alloc(uc, n)
    }

    #[allow(clippy::type_complexity)]
    fn take_call(uc: &mut Uc) -> (u32, Vec<u32>, Vec<(u32, Vec<u32>)>, Option<u32>) {
        match uc.get_data_mut().pending.take() {
            Some(Action::Call { target, args, rest, set_eax, .. }) => (target, args, rest, set_eax),
            _ => panic!("no guest callback queued"),
        }
    }

    #[test]
    fn create_registers_an_object_and_enumerate_offers_tcpip() {
        let mut uc = com_uc();
        let out = scratch(&mut uc, 4);
        assert_eq!(create(&mut uc, out), DP_OK);
        let stub = rd32(&uc, rd32(&uc, rd32(&uc, out)));
        assert_eq!(uc.get_data().com.method(stub), Some(("IDirectPlay", "QueryInterface")));
        let object = rd32(&uc, out);
        assert_eq!(
            call_method(&mut uc, "QueryInterface", &[object, 0, out, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0),
            Some(0)
        );
        assert_ne!(rd32(&uc, out), object);
        assert_eq!(call_method(&mut uc, "Release", &[object, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0), Some(0));
        assert!(enumerate(&mut uc, 0x40_1000, 0xc0de, 0x7f00_0100).is_none());
        let (target, args, rest, eax) = take_call(&mut uc);
        assert_eq!((target, args[2], args[4], eax, rest.len()), (0x40_1000, 6, 0xc0de, Some(DP_OK), 0));
        assert_eq!(rd_bytes(&uc, args[0], 16), rl_host::dplay::GUID_TCPIP);
        assert!(rd_cstr(&uc, args[1]).contains("TCP/IP"));
    }

    #[test]
    fn caps_and_trivial_methods() {
        let mut uc = com_uc();
        let caps = scratch(&mut uc, 64);
        wr32(&mut uc, caps, 40);
        assert_eq!(call(&mut uc, "GetCaps", &[caps]), Some(DP_OK));
        assert_eq!((rd32(&uc, caps + 20), rd32(&uc, caps + 24)), (4, 10000));
        let small = scratch(&mut uc, 64);
        wr32(&mut uc, small, 8);
        call(&mut uc, "GetCaps", &[small]);
        assert_eq!(rd32(&uc, small + 20), 0, "structures older than 40 bytes are left alone");
        for m in [
            "InitializeConnection",
            "SetSessionDesc",
            "SetPlayerName",
            "SetPlayerData",
            "EnableNewPlayers",
            "Initialize",
        ] {
            assert_eq!(call(&mut uc, m, &[]), Some(DP_OK), "{m}");
        }
        assert_eq!(call(&mut uc, "Frobnicate", &[]), Some(DPERR_GENERIC));
        assert_eq!(
            call(&mut uc, "Send", &[1, 2, 0x40_2000, 4]),
            Some(DP_OK),
            "sending with no session is dropped quietly"
        );
        assert_eq!(call(&mut uc, "DestroyPlayer", &[9]), Some(DP_OK));
    }

    #[test]
    fn player_and_session_calls() {
        let mut uc = com_uc();
        let (id, name) = (scratch(&mut uc, 4), scratch(&mut uc, 16));
        wr_cstr(&mut uc, 0x40_2000, "alice", 16);
        wr32(&mut uc, name + 8, 0x40_2000);
        assert_eq!(call(&mut uc, "CreatePlayer", &[id, name]), Some(DPERR_GENERIC), "no session yet");
        assert_eq!(rd32(&uc, id), 0);
        // No players: EnumPlayers returns at once without calling the guest.
        assert_eq!(call(&mut uc, "EnumPlayers", &[0, 0x40_1000, 0, 0]), Some(DP_OK));
        assert!(uc.get_data().pending.is_none());
        // Joining a session nobody advertised, then opening one.
        let sd = scratch(&mut uc, 80);
        wr32(&mut uc, sd + 8, 0x1234_5678);
        wr_cstr(&mut uc, 0x40_2020, "room", 16);
        wr32(&mut uc, sd + 48, 0x40_2020);
        assert_eq!(call(&mut uc, "Open", &[sd, 1]), Some(DPERR_GENERIC));
        assert_eq!(call(&mut uc, "Open", &[sd, 2]), Some(DP_OK));
        assert_eq!(call(&mut uc, "CreatePlayer", &[id, name]), Some(DP_OK));
        assert_eq!(rd32(&uc, id), 1);
        // Session description: the buffer size is reported either way.
        let (buf, size) = (scratch(&mut uc, 128), scratch(&mut uc, 4));
        wr32(&mut uc, size, 10);
        assert_eq!(call(&mut uc, "GetSessionDesc", &[buf, size]), Some(rl_host::dplay::DPERR_BUFFERTOOSMALL));
        assert_eq!((rd32(&uc, size), rd32(&uc, buf)), (85, 0));
        assert_eq!(call(&mut uc, "GetSessionDesc", &[buf, size]), Some(DP_OK));
        assert_eq!((rd32(&uc, buf), rd32(&uc, buf + 8), rd32(&uc, buf + 44)), (80, 0x1234_5678, 1));
        assert_eq!(rd_cstr(&uc, rd32(&uc, buf + 48)), "room");
        // The player, shown to the guest's callback.
        assert!(call(&mut uc, "EnumPlayers", &[0, 0x40_1000, 0xc0de, 0]).is_none());
        let (target, args, rest, eax) = take_call(&mut uc);
        assert_eq!((target, args[0], args[4], eax, rest.len()), (0x40_1000, 1, 0xc0de, Some(DP_OK), 0));
        assert_eq!(rd_cstr(&uc, rd32(&uc, args[2] + 8)), "alice");
        assert_eq!(call(&mut uc, "Close", &[]), Some(DP_OK));
    }

    #[test]
    fn enum_sessions_with_nothing_found_asks_for_a_host_address() {
        let mut uc = com_uc();
        assert!(call(&mut uc, "EnumSessions", &[0, 0, 0x40_1000, 0xabc]).is_none());
        let (target, args, rest, eax) = take_call(&mut uc);
        // Only the final DPESC_TIMEDOUT callback: no session, flag 1.
        assert_eq!((target, args[0], args[2], args[3], eax, rest.len()), (0x40_1000, 0, 1, 0xabc, Some(DP_OK), 0));
        assert!(uc.get_data().ui.want_host_address);
    }

    #[test]
    fn receive_writes_the_message_through_its_pointers() {
        let mut uc = com_uc();
        let (from, to, size, buf) =
            (scratch(&mut uc, 4), scratch(&mut uc, 4), scratch(&mut uc, 4), scratch(&mut uc, 256));
        let recv = |uc: &mut Uc| call(uc, "Receive", &[from, to, 0, buf, size]).unwrap();
        assert_eq!(recv(&mut uc), rl_host::dplay::DPERR_NOMESSAGES);
        let queue = &mut uc.get_data_mut().com.dplay.queue;
        queue.push_back(Message { from: 5, to: 6, data: b"payload".to_vec() });
        queue.push_back(Message::player_joined(5, "bob", 2));
        let count = scratch(&mut uc, 4);
        call(&mut uc, "GetMessageCount", &[0, count]);
        assert_eq!(rd32(&uc, count), 2);
        wr32(&mut uc, size, 4);
        assert_eq!(recv(&mut uc), rl_host::dplay::DPERR_BUFFERTOOSMALL);
        assert_eq!((rd32(&uc, size), rd32(&uc, buf)), (7, 0));
        assert_eq!(recv(&mut uc), DP_OK);
        assert_eq!((rd32(&uc, from), rd32(&uc, to), rd32(&uc, size)), (5, 6, 7));
        assert_eq!(rd_bytes(&uc, buf, 7), b"payload");
        wr32(&mut uc, size, 256);
        assert_eq!(recv(&mut uc), DP_OK);
        assert_eq!((rd32(&uc, from), rd32(&uc, buf), rd32(&uc, buf + 8)), (0, 3, 5));
        assert_eq!(rd_cstr(&uc, rd32(&uc, buf + 32)), "bob");
    }
}
