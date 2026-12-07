//! DirectPlay enumerations as plain lists: which service providers, sessions and players the game is
//! shown. The guest-memory records and the guest callbacks stay with the caller (the COM stubs in
//! `rl-hybrid`, or native code), so nothing here needs the emulated CPU.

pub use rl_net::net::{Net, SessionInfo};
use std::time::{Duration, Instant};

/// DPSPGUID_TCPIP: the only provider we offer.
pub const GUID_TCPIP: [u8; 16] =
    [0xe0, 0x5e, 0xe9, 0x36, 0x77, 0x85, 0xcf, 0x11, 0x96, 0x0c, 0x00, 0x80, 0xc7, 0x53, 0x4e, 0x82];

/// How long the first `EnumSessions` waits for discovery replies, and how often it looks.
const DISCOVERY_WAIT: Duration = Duration::from_millis(700);
const DISCOVERY_POLL: Duration = Duration::from_millis(50);

/// One service provider for `DirectPlayEnumerate`'s callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub guid: [u8; 16],
    pub name: &'static str,
    /// DirectPlay version passed to the callback (major, minor).
    pub major: u32,
    pub minor: u32,
}

/// The service providers, in callback order.
pub fn providers() -> Vec<Provider> {
    vec![Provider { guid: GUID_TCPIP, name: "Internet / LAN (TCP/IP)", major: 6, minor: 0 }]
}

/// The result of `EnumSessions`.
#[derive(Clone, Debug, Default)]
pub struct SessionList {
    /// Sessions for the requested application, in callback order.
    pub sessions: Vec<SessionInfo>,
    /// Nobody answered on the LAN and the user was not asked yet: ask for the host's address.
    pub ask_host_address: bool,
}

/// What the enumerations read from the network: [`Net`], or a fixed list in tests.
pub trait Network {
    fn start_discovery(&self);
    fn sessions(&self) -> Vec<SessionInfo>;
    fn session_by_guid(&self, guid: &[u8; 16]) -> Option<SessionInfo>;
    /// All known players: (id, name, is local).
    fn players(&self) -> Vec<(u32, String, bool)>;
    /// How long the first `EnumSessions` waits for a discovery reply.
    fn discovery_wait(&self) -> Duration {
        DISCOVERY_WAIT
    }
}

/// No network: no sessions, no players, no waiting (a difftest's [`Service`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Offline;

impl Network for Offline {
    fn start_discovery(&self) {}
    fn sessions(&self) -> Vec<SessionInfo> {
        Vec::new()
    }
    fn session_by_guid(&self, _guid: &[u8; 16]) -> Option<SessionInfo> {
        None
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        Vec::new()
    }
    fn discovery_wait(&self) -> Duration {
        Duration::ZERO
    }
}

impl Network for Net {
    fn start_discovery(&self) {
        Net::start_discovery(self)
    }
    fn sessions(&self) -> Vec<SessionInfo> {
        Net::sessions(self)
    }
    fn session_by_guid(&self, guid: &[u8; 16]) -> Option<SessionInfo> {
        Net::session_by_guid(self, guid)
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        Net::players(self)
    }
}

/// The enumeration service over the network state and the join screen's "asked for a host" flag.
pub struct DirectPlay<'a, N: Network = Net> {
    pub net: &'a N,
    /// Already asked the user for a host address for this join screen (cleared by `Close`).
    pub asked_host: &'a mut bool,
}

impl<N: Network> DirectPlay<'_, N> {
    /// `DirectPlayEnumerate`.
    pub fn providers(&self) -> Vec<Provider> {
        providers()
    }

    /// `EnumSessions`: starts discovery, waits up to 700 ms for a first reply, and returns the
    /// sessions of `app` (all sessions when `app` is zero).
    pub fn enum_sessions(&mut self, app: [u8; 16]) -> SessionList {
        self.net.start_discovery();
        let t0 = Instant::now();
        while self.net.sessions().is_empty() && t0.elapsed() < self.net.discovery_wait() {
            std::thread::sleep(DISCOVERY_POLL);
        }
        let sessions: Vec<SessionInfo> =
            self.net.sessions().into_iter().filter(|s| app == [0; 16] || s.app_guid == app).collect();
        let mut ask_host_address = false;
        if sessions.is_empty() && !*self.asked_host {
            *self.asked_host = true;
            ask_host_address = true;
        } else if !sessions.is_empty() {
            *self.asked_host = false;
        }
        SessionList { sessions, ask_host_address }
    }

    /// `EnumPlayers`: the players of the discovered session `session`, or of our own session when
    /// `None`. An unknown session has no players.
    pub fn enum_players(&self, session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
        match session {
            Some(g) => self.net.session_by_guid(g).map(|s| s.players).unwrap_or_default(),
            None => self.net.players().into_iter().map(|(i, n, _)| (i, n)).collect(),
        }
    }
}

/// The DirectPlay enumerations as a host service (`Services::dplay`), for native code that runs
/// the guest callbacks itself. Asking the user for a host address (nobody answered on the LAN) is
/// the service's business, so the lists are all the caller sees.
pub trait Service {
    /// `DirectPlayEnumerate`'s providers, in callback order.
    fn providers(&mut self) -> Vec<Provider>;
    /// `EnumSessions`'s sessions of application `app` (all when zero), in callback order.
    fn enum_sessions(&mut self, app: [u8; 16]) -> Vec<SessionInfo>;
    /// `EnumPlayers`'s players (id, name) of the discovered session `session`, or of our own
    /// session when `None`.
    fn enum_players(&mut self, session: Option<&[u8; 16]>) -> Vec<(u32, String)>;
}

impl<S: Service + ?Sized> Service for &mut S {
    fn providers(&mut self) -> Vec<Provider> {
        (**self).providers()
    }
    fn enum_sessions(&mut self, app: [u8; 16]) -> Vec<SessionInfo> {
        (**self).enum_sessions(app)
    }
    fn enum_players(&mut self, session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
        (**self).enum_players(session)
    }
}

/// A [`Service`] that owns its network and flags (test and difftest backends; the machine in
/// `rl-hybrid` keeps its own). `want_host_address` is set when the user should be asked for a
/// host's address.
#[derive(Default)]
pub struct Enumerator<N: Network = Net> {
    pub net: N,
    pub asked_host: bool,
    pub want_host_address: bool,
}

impl<N: Network> Service for Enumerator<N> {
    fn providers(&mut self) -> Vec<Provider> {
        providers()
    }
    fn enum_sessions(&mut self, app: [u8; 16]) -> Vec<SessionInfo> {
        let l = DirectPlay { net: &self.net, asked_host: &mut self.asked_host }.enum_sessions(app);
        self.want_host_address |= l.ask_host_address;
        l.sessions
    }
    fn enum_players(&mut self, session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
        DirectPlay { net: &self.net, asked_host: &mut self.asked_host }.enum_players(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Fake {
        sessions: Vec<SessionInfo>,
        players: Vec<(u32, String, bool)>,
        discovering: Cell<bool>,
    }

    impl Network for Fake {
        fn start_discovery(&self) {
            self.discovering.set(true);
        }
        fn sessions(&self) -> Vec<SessionInfo> {
            self.sessions.clone()
        }
        fn session_by_guid(&self, guid: &[u8; 16]) -> Option<SessionInfo> {
            self.sessions.iter().find(|s| &s.guid == guid).cloned()
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            self.players.clone()
        }
    }

    fn session(n: u8, app: u8, players: &[(u32, &str)]) -> SessionInfo {
        SessionInfo {
            guid: [n; 16],
            app_guid: [app; 16],
            name: format!("s{n}"),
            players: players.iter().map(|(i, s)| (*i, s.to_string())).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn one_tcpip_provider() {
        let p = providers();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].guid, p[0].name, p[0].major, p[0].minor), (GUID_TCPIP, "Internet / LAN (TCP/IP)", 6, 0));
    }

    #[test]
    fn no_sessions_asks_for_a_host_once() {
        let net = Fake::default();
        let mut asked = false;
        let mut dp = DirectPlay { net: &net, asked_host: &mut asked };
        let l = dp.enum_sessions([0; 16]);
        assert!(net.discovering.get());
        assert!(l.sessions.is_empty() && l.ask_host_address);
        let l = dp.enum_sessions([0; 16]);
        assert!(l.sessions.is_empty() && !l.ask_host_address, "not asked twice for the same screen");
        assert!(asked);
    }

    #[test]
    fn one_and_two_sessions_filtered_by_application() {
        let mut net = Fake { sessions: vec![session(1, 7, &[])], ..Default::default() };
        let mut asked = true;
        let l = DirectPlay { net: &net, asked_host: &mut asked }.enum_sessions([0; 16]);
        assert_eq!((l.sessions.len(), l.sessions[0].name.as_str(), l.ask_host_address), (1, "s1", false));
        assert!(!asked, "finding a session clears the flag");

        net.sessions.push(session(2, 8, &[]));
        let mut dp = DirectPlay { net: &net, asked_host: &mut asked };
        let names = |l: SessionList| l.sessions.into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(dp.enum_sessions([0; 16])), ["s1", "s2"]);
        assert_eq!(names(dp.enum_sessions([8; 16])), ["s2"]);
        let l = dp.enum_sessions([9; 16]);
        assert!(l.sessions.is_empty() && l.ask_host_address, "other applications' sessions do not count");
    }

    #[test]
    fn players_of_our_session_and_of_a_discovered_one() {
        let mut net = Fake {
            sessions: vec![session(1, 7, &[]), session(2, 7, &[(5, "bob")]), session(3, 7, &[(5, "bob"), (6, "eve")])],
            ..Default::default()
        };
        let mut asked = false;
        let dp = DirectPlay { net: &net, asked_host: &mut asked };
        assert!(dp.enum_players(None).is_empty());
        assert!(dp.enum_players(Some(&[1; 16])).is_empty());
        assert_eq!(dp.enum_players(Some(&[2; 16])), [(5, "bob".to_string())]);
        assert_eq!(dp.enum_players(Some(&[3; 16])), [(5, "bob".to_string()), (6, "eve".to_string())]);
        assert!(dp.enum_players(Some(&[4; 16])).is_empty(), "unknown session");

        net.players = vec![(1, "alice".into(), true)];
        let dp = DirectPlay { net: &net, asked_host: &mut asked };
        assert_eq!(dp.enum_players(None), [(1, "alice".to_string())]);
        net.players.push((2, "carol".into(), false));
        let dp = DirectPlay { net: &net, asked_host: &mut asked };
        assert_eq!(dp.enum_players(None), [(1, "alice".to_string()), (2, "carol".to_string())]);
    }

    #[test]
    fn the_enumerator_service_asks_for_a_host_through_its_flag() {
        let mut e = Enumerator { net: Offline, ..Default::default() };
        {
            let mut s: &mut dyn Service = &mut e;
            assert_eq!(Service::providers(&mut s), providers());
            assert!(s.enum_sessions([0; 16]).is_empty());
            assert!(s.enum_players(None).is_empty() && s.enum_players(Some(&[1; 16])).is_empty());
        }
        assert!(e.want_host_address && e.asked_host);
        e.want_host_address = false;
        e.enum_sessions([0; 16]);
        assert!(!e.want_host_address, "asked once per join screen");
        let mut e = Enumerator {
            net: Fake { sessions: vec![session(1, 7, &[(5, "bob")])], ..Default::default() },
            ..Default::default()
        };
        assert_eq!(e.enum_sessions([7; 16]).len(), 1);
        assert_eq!(e.enum_players(Some(&[1; 16])), [(5, "bob".to_string())]);
        assert!(!e.want_host_address);
    }
}
