//! Network transport for multiplayer, replacing DirectPlay's service providers.
//!
//! One machine hosts: it listens on a TCP port and relays messages between the players
//! (a star topology; sessions have at most four players). Hosts also answer UDP discovery
//! requests so other machines on the LAN (or an address given explicitly) can list the
//! session. All sockets use `TCP_NODELAY`: the game sends many small messages and the
//! original provider's acknowledgements were what made online play sluggish.

use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::chat;

mod relayed;

pub const PORT: u16 = 47624;
/// The version of this protocol (F08, MP-02). A host refuses a peer of another version: 2 added the
/// peer's identity to `HELLO`, the host's answer (`WELCOME` or `REFUSE`) and `SYNC` frames.
pub const PROTOCOL: u8 = 2;
/// How a refused join's error starts ([`Net::join`]).
pub const REFUSED: &str = "refused by the host: ";
/// The largest frame accepted (a resync snapshot is the largest; MP-02).
const MAX_FRAME: usize = 64 << 20;
/// The largest frame accepted before a peer is let in, and of a session's description.
const SMALL_FRAME: usize = 4096;
const MAGIC_REQ: &[u8] = b"RLD1?";
const MAGIC_REPLY: &[u8] = b"RLD1!";

#[derive(Clone, Debug, Default)]
pub struct SessionInfo {
    pub guid: [u8; 16],
    pub app_guid: [u8; 16],
    pub name: String,
    pub max_players: u32,
    pub flags: u32,
    pub players: Vec<(u32, String)>,
    /// Where the host listens (filled in on discovery).
    pub addr: Option<SocketAddr>,
}

#[derive(Debug)]
pub enum Event {
    PlayerAdd {
        id: u32,
        name: String,
    },
    PlayerDel {
        id: u32,
    },
    Data {
        from: u32,
        to: u32,
        data: Vec<u8>,
    },
    SessionLost,
    /// A frame of the host's own sync channel ([`Net::send_sync`], MP-02), never shown to the game.
    /// `from`: on the host, the connection it came on (a peer); on a peer, 0 (the host).
    Sync {
        from: u32,
        data: Vec<u8>,
    },
    /// What player `from` wrote to everyone ([`Net::send_chat`], P6-84), never shown to the game. `from` is by the
    /// connection it came on, not by what the message says.
    Chat {
        from: u32,
        text: Vec<u8>,
    },
}

/// What a peer must share with the host to play with it (MP-02): checked when it connects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// The program's build.
    pub build: String,
    /// The rules profile (`docs/FIXES.md`).
    pub rules: String,
    /// A hash of the game files the simulation reads (the exe, its rule files, the network maps) and
    /// of every file the player's mods replace.
    pub content: u64,
}

impl Identity {
    fn encode(&self, out: &mut Vec<u8>) {
        put_str(out, &self.build);
        put_str(out, &self.rules);
        out.extend_from_slice(&self.content.to_le_bytes());
    }

    fn decode(d: &[u8], p: &mut usize) -> Identity {
        let build = get_str(d, p);
        let rules = get_str(d, p);
        let content = d.get(*p..*p + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()));
        *p += 8;
        Identity { build, rules, content }
    }

    /// Why a peer with `theirs` may not join a host with `self`, if it may not.
    pub fn refusal(&self, theirs: &Identity) -> Option<String> {
        if self.build != theirs.build {
            Some(format!("another build (host {}, player {})", self.build, theirs.build))
        } else if self.rules != theirs.rules {
            Some(format!("another rules profile (host {}, player {})", self.rules, theirs.rules))
        } else if self.content != theirs.content {
            Some(format!(
                "other game files: the exe, its rule files or the network maps (host {:016x}, player {:016x})",
                self.content, theirs.content
            ))
        } else {
            None
        }
    }
}

struct Conn {
    stream: TcpStream,
    /// Players created through this connection (host side).
    players: Vec<u32>,
    /// The last [`ROUND_TRIPS`] answers to [`PING`] took so long.
    round_trips: VecDeque<Duration>,
}

struct Core {
    /// What [`PING`] counts from.
    began: Instant,
    hosting: bool,
    /// TCP port the host listens on (0 until `host` runs).
    listen_port: u16,
    joined: bool,
    session: SessionInfo,
    next_id: u32,
    /// All known players: (id, name, is local to this process).
    players: Vec<(u32, String, bool)>,
    conns: HashMap<u32, Conn>,
    next_conn: u32,
    /// Client side: the connection to the host.
    host_stream: Option<TcpStream>,
    assigned: Option<Sender<u32>>,
    sessions: HashMap<[u8; 16], (SessionInfo, Instant)>,
    extra_hosts: Vec<String>,
    discovering: bool,
    /// Public address learned through UPnP (shown to the host).
    pub public: Option<String>,
    /// Client side: players that already existed when we connected are only listed, not announced.
    initial_sync: bool,
    upnp: Option<crate::upnp::Mapping>,
    /// The discovery answer thread: stop flag, UDP port it listens on, join handle.
    responder: Option<(Arc<AtomicBool>, u16, JoinHandle<()>)>,
    /// What this copy tells a host, or checks a joining peer against.
    identity: Identity,
    /// The way through a relay (P6-50).
    relay: relayed::Relay,
    /// Every thread that reads a connection holds one: how many there are.
    readers: Arc<()>,
}

pub struct Net {
    /// Discovery (UDP) and preferred hosting (TCP) port; `PORT` unless a test or `RL_NET_PORT` chose another.
    port: u16,
    /// `RL_NET_LOOPBACK`: every socket on 127.0.0.1, no LAN broadcast, a fixed session id (the
    /// two-copy test harness, `rl-tool mp-pair`).
    loopback: bool,
    core: Arc<Mutex<Core>>,
    tx: Sender<Event>,
    pub rx: Receiver<Event>,
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    out.push(b.len().min(255) as u8);
    out.extend_from_slice(&b[..b.len().min(255)]);
}

fn get_str(d: &[u8], p: &mut usize) -> String {
    let n = *d.get(*p).unwrap_or(&0) as usize;
    let s = d.get(*p + 1..*p + 1 + n).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    *p += 1 + n;
    s
}

fn get_u32(d: &[u8], p: &mut usize) -> u32 {
    let v = d.get(*p..*p + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    *p += 4;
    v
}

fn encode_session(s: &SessionInfo, tcp_port: u16) -> Vec<u8> {
    let mut o = Vec::new();
    o.extend_from_slice(&s.guid);
    o.extend_from_slice(&s.app_guid);
    put_str(&mut o, &s.name);
    o.extend_from_slice(&s.max_players.to_le_bytes());
    o.extend_from_slice(&s.flags.to_le_bytes());
    o.extend_from_slice(&tcp_port.to_le_bytes());
    o.push(s.players.len() as u8);
    for (id, n) in &s.players {
        o.extend_from_slice(&id.to_le_bytes());
        put_str(&mut o, n);
    }
    o
}

fn decode_session(d: &[u8]) -> Option<(SessionInfo, u16)> {
    if d.len() < 32 {
        return None;
    }
    let mut s = SessionInfo::default();
    s.guid.copy_from_slice(&d[..16]);
    s.app_guid.copy_from_slice(&d[16..32]);
    let mut p = 32;
    s.name = get_str(d, &mut p);
    s.max_players = get_u32(d, &mut p);
    s.flags = get_u32(d, &mut p);
    let port = d.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
    p += 2;
    let n = *d.get(p)? as usize;
    p += 1;
    for _ in 0..n {
        let id = get_u32(d, &mut p);
        let name = get_str(d, &mut p);
        s.players.push((id, name));
    }
    Some((s, port))
}

fn write_frame(s: &mut TcpStream, payload: &[u8]) -> bool {
    let mut buf = Vec::with_capacity(payload.len() + 4);
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(payload);
    s.write_all(&buf).is_ok()
}

fn read_frame(s: &mut TcpStream) -> Option<Vec<u8>> {
    read_frame_up_to(s, MAX_FRAME)
}

fn read_frame_up_to(s: &mut TcpStream, max: usize) -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len).ok()?;
    let n = u32::from_le_bytes(len) as usize;
    if n > max {
        return None;
    }
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).ok()?;
    Some(buf)
}

// Frame kinds.
const HELLO: u8 = 1;
const SESSION: u8 = 2;
const PLAYER_ADD: u8 = 3;
const PLAYER_DEL: u8 = 4;
const DATA: u8 = 5;
const REQ_PLAYER: u8 = 6;
const PLAYER_ASSIGN: u8 = 7;
/// The host's answer to `HELLO`: the peer may join (then `SESSION` follows).
const WELCOME: u8 = 8;
/// The host's answer to `HELLO`: the peer may not join, and why (then the host closes).
const REFUSE: u8 = 9;
/// The sync channel: a peer to the host, or the host to every peer.
const SYNC: u8 = 10;
/// The chat (P6-84). A peer to the host: the text. The host to every other peer: who wrote it, and the text.
const CHAT: u8 = 15;
/// The host asks a peer for an answer ([`PONG`]) with the same 8 bytes, its own clock (fix C55). 11 and 12 are the
/// relay's ([`relayed`]).
const PING: u8 = 13;
const PONG: u8 = 14;

/// How long a closed connection waits for the other side to have read everything.
const LINGER: Duration = Duration::from_secs(1);

/// How many round trips are kept of each connection.
const ROUND_TRIPS: usize = 16;

impl Default for Net {
    fn default() -> Self {
        Self::new()
    }
}

impl Net {
    /// A `Net` that discovers and hosts on `port` instead of `PORT` (tests use their own port).
    pub fn with_port(port: u16) -> Net {
        let mut n = Net::new();
        n.port = port;
        n
    }

    pub fn new() -> Net {
        let (tx, rx) = channel();
        let extra_hosts = std::env::var("RL_JOIN")
            .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        let core = Core {
            began: Instant::now(),
            hosting: false,
            listen_port: 0,
            joined: false,
            session: SessionInfo::default(),
            next_id: 1,
            players: Vec::new(),
            conns: HashMap::new(),
            next_conn: 1,
            host_stream: None,
            assigned: None,
            sessions: HashMap::new(),
            extra_hosts,
            discovering: false,
            public: None,
            initial_sync: false,
            upnp: None,
            responder: None,
            identity: Identity::default(),
            relay: Default::default(),
            readers: Arc::default(),
        };
        let port = std::env::var("RL_NET_PORT").ok().and_then(|p| p.parse().ok()).filter(|p| *p != 0).unwrap_or(PORT);
        let loopback = std::env::var_os("RL_NET_LOOPBACK").is_some();
        let net = Net { port, loopback, core: Arc::new(Mutex::new(core)), tx, rx };
        net.use_relay(std::env::var("RL_RELAY").ok());
        net
    }

    /// A `Net` on loopback only (as with `RL_NET_LOOPBACK`) on `port`.
    pub fn loopback_on(port: u16) -> Net {
        let mut n = Net::new();
        n.port = port;
        n.loopback = true;
        n
    }

    /// The address every socket binds to: 127.0.0.1 on loopback, else all interfaces.
    fn bind_ip(&self) -> Ipv4Addr {
        if self.loopback { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED }
    }

    /// The address other players reach us at: [`Net::local_ip`], or 127.0.0.1 on loopback.
    pub fn reachable_ip(&self) -> Option<std::net::IpAddr> {
        if self.loopback { Some(Ipv4Addr::LOCALHOST.into()) } else { Net::local_ip() }
    }

    /// What this copy tells a host when it joins, and checks joining peers against when it hosts.
    pub fn set_identity(&self, identity: Identity) {
        self.core.lock().unwrap().identity = identity;
    }

    /// Changes the rules of the identity: the player chose them after the set-up (P6-40).
    pub fn set_identity_rules(&self, rules: &str) {
        self.core.lock().unwrap().identity.rules = rules.into();
    }

    /// Whether this copy hosts a session.
    pub fn hosting(&self) -> bool {
        self.core.lock().unwrap().hosting
    }

    /// Sends a frame of the sync channel: a peer's goes to the host, the host's to every peer.
    pub fn send_sync(&self, data: &[u8]) {
        let mut f = Vec::with_capacity(data.len() + 1);
        f.push(SYNC);
        f.extend_from_slice(data);
        let mut c = self.core.lock().unwrap();
        if c.hosting {
            broadcast(&mut c, &f, None);
        } else if let Some(s) = c.host_stream.as_mut() {
            write_frame(s, &f);
        }
    }

    /// Sends `text` to all the other players, as the player of this copy (P6-84). One that is too long is not sent.
    pub fn send_chat(&self, text: &[u8]) {
        if !chat::fits(text) {
            return;
        }
        let mut c = self.core.lock().unwrap();
        if c.hosting {
            let Some(id) = c.players.iter().find(|p| p.2).map(|p| p.0) else { return };
            broadcast(&mut c, &chat_frame(id, text), None);
        } else if let Some(s) = c.host_stream.as_mut() {
            let mut f = vec![CHAT];
            f.extend_from_slice(text);
            write_frame(s, &f);
        }
    }

    /// The host: asks every peer for an answer, for [`Net::round_trips`].
    pub fn ping(&self) {
        let mut c = self.core.lock().unwrap();
        if c.hosting {
            let mut f = vec![PING];
            f.extend_from_slice(&(c.began.elapsed().as_micros() as u64).to_le_bytes());
            broadcast(&mut c, &f, None);
        }
    }

    /// The host: the last round trips of each connection with a player, the oldest first.
    pub fn round_trips(&self) -> Vec<Vec<Duration>> {
        let c = self.core.lock().unwrap();
        c.conns.values().filter(|c| !c.players.is_empty()).map(|c| c.round_trips.iter().copied().collect()).collect()
    }

    /// TCP port this process is hosting on, once `host` has run.
    #[cfg(test)]
    pub fn listen_port(&self) -> u16 {
        self.core.lock().unwrap().listen_port
    }

    /// Starts looking for sessions on the LAN and at any `RL_JOIN` addresses.
    pub fn start_discovery(&self) {
        self.sessions_asked();
        {
            let mut c = self.core.lock().unwrap();
            if c.discovering {
                return;
            }
            c.discovering = true;
        }
        let core = self.core.clone();
        let (port, loopback, ip) = (self.port, self.loopback, self.bind_ip());
        thread::spawn(move || {
            let Ok(sock) = UdpSocket::bind((ip, 0)) else { return };
            let _ = sock.set_broadcast(!loopback);
            let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
            let mut last_send = Instant::now() - Duration::from_secs(10);
            let mut buf = [0u8; 2048];
            loop {
                if !core.lock().unwrap().discovering {
                    return;
                }
                if last_send.elapsed() > Duration::from_millis(1000) {
                    last_send = Instant::now();
                    let targets: Vec<String> = core.lock().unwrap().extra_hosts.clone();
                    if !loopback {
                        let _ = sock.send_to(MAGIC_REQ, (Ipv4Addr::BROADCAST, port));
                    }
                    let _ = sock.send_to(MAGIC_REQ, (Ipv4Addr::LOCALHOST, port));
                    for t in targets {
                        let t = if t.contains(':') { t } else { format!("{t}:{port}") };
                        if let Ok(mut it) = t.to_socket_addrs()
                            && let Some(a) = it.next()
                        {
                            let _ = sock.send_to(MAGIC_REQ, a);
                        }
                    }
                }
                if let Ok((n, from)) = sock.recv_from(&mut buf)
                    && buf[..n].starts_with(MAGIC_REPLY)
                    && let Some((mut s, port)) = decode_session(&buf[MAGIC_REPLY.len()..n])
                {
                    s.addr = Some(SocketAddr::new(from.ip(), port));
                    core.lock().unwrap().sessions.insert(s.guid, (s, Instant::now()));
                }
            }
        });
    }

    #[cfg(test)]
    pub fn stop_discovery(&self) {
        self.core.lock().unwrap().discovering = false;
    }

    /// Adds an address (`host` or `host:port`) to probe for sessions, e.g. typed by the user; or, with
    /// a relay set, a room's code.
    pub fn add_host(&self, host: &str) {
        if self.browse_code(host) {
            return;
        }
        let mut c = self.core.lock().unwrap();
        let h = host.trim().to_string();
        if !h.is_empty() && !c.extra_hosts.contains(&h) {
            c.extra_hosts.push(h);
        }
    }

    /// Local address other machines on the LAN can reach us at (best effort).
    pub fn local_ip() -> Option<std::net::IpAddr> {
        // Connecting a UDP socket sends nothing; it only selects the outgoing interface.
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        s.connect((Ipv4Addr::new(8, 8, 8, 8), 80)).ok()?;
        Some(s.local_addr().ok()?.ip())
    }

    /// Sessions heard from in the last few seconds.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        let c = self.core.lock().unwrap();
        let mut v: Vec<SessionInfo> =
            c.sessions.values().filter(|(_, t)| t.elapsed() < Duration::from_secs(4)).map(|(s, _)| s.clone()).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub fn session_by_guid(&self, guid: &[u8; 16]) -> Option<SessionInfo> {
        self.core.lock().unwrap().sessions.get(guid).map(|(s, _)| s.clone())
    }

    /// Creates a session: listens for players and answers discovery requests.
    pub fn host(&self, mut info: SessionInfo) -> Result<(), String> {
        let listener = TcpListener::bind((self.bind_ip(), self.port))
            .or_else(|_| TcpListener::bind((self.bind_ip(), 0)))
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        // The guest picked guidInstance; make sure it is unique per hosting run.
        if info.guid == [0; 16] && self.loopback {
            // Two copies on one machine compare their memory: no clock in it.
            info.guid = *b"rl loopback sess";
        } else if info.guid == [0; 16] {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos());
            info.guid = t.to_le_bytes();
        }
        {
            let mut c = self.core.lock().unwrap();
            c.relay.reset();
            c.hosting = true;
            c.listen_port = port;
            c.session = info;
        }
        eprintln!("[net] hosting on TCP port {port}");
        // Ask the router to forward the port (in the background; it can take a few seconds).
        if std::env::var_os("RL_NO_UPNP").is_none()
            && !self.loopback
            && let Some(ip) = Net::local_ip()
        {
            let core = self.core.clone();
            thread::spawn(move || {
                if let Some(m) = crate::upnp::map_port(port, ip) {
                    eprintln!("[net] UPnP: port {port} open, public address {:?}", m.external_ip);
                    let mut c = core.lock().unwrap();
                    c.public = m.external_ip.clone().map(|a| format!("{a}:{port}"));
                    c.upnp = Some(m);
                } else {
                    eprintln!("[net] UPnP not available");
                }
            });
        }
        // Session answers for discovery.
        self.stop_responder();
        if let Ok(udp) = UdpSocket::bind((self.bind_ip(), self.port)) {
            let core = self.core.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = stop.clone();
            let udp_port = udp.local_addr().map_or(self.port, |a| a.port());
            let handle = thread::spawn(move || {
                let mut buf = [0u8; 64];
                let _ = udp.set_read_timeout(Some(Duration::from_millis(300)));
                loop {
                    if stop_flag.load(Ordering::SeqCst) || !core.lock().unwrap().hosting {
                        return;
                    }
                    if let Ok((n, from)) = udp.recv_from(&mut buf)
                        && &buf[..n] == MAGIC_REQ
                    {
                        let c = core.lock().unwrap();
                        let mut reply = MAGIC_REPLY.to_vec();
                        reply.extend(encode_session(&described(&c), port));
                        let _ = udp.send_to(&reply, from);
                    }
                }
            });
            self.core.lock().unwrap().responder = Some((stop, udp_port, handle));
        }
        let core = self.core.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                if !core.lock().unwrap().hosting {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let _ = stream.set_nodelay(true);
                let (core, tx) = (core.clone(), tx.clone());
                thread::spawn(move || serve_client(stream, core, tx, false));
            }
        });
        let epoch = self.core.lock().unwrap().relay.epoch;
        relayed::keep_alive(&self.core, epoch);
        self.host_relayed();
        Ok(())
    }

    /// Joins a discovered session. A host that refuses us (another protocol, build, rules profile or
    /// game files) makes it fail with [`REFUSED`] and the host's reason.
    pub fn join(&self, info: &SessionInfo) -> Result<(), String> {
        // Without an address it was found over the relay.
        let Some(addr) = info.addr else { return self.join_by_code(info) };
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| e.to_string())?;
        self.join_over(stream, info, false)
    }

    fn join_over(&self, mut stream: TcpStream, info: &SessionInfo, relayed: bool) -> Result<(), String> {
        let _ = stream.set_nodelay(true);
        let mut hello = vec![HELLO, PROTOCOL];
        put_str(&mut hello, "player");
        self.core.lock().unwrap().identity.encode(&mut hello);
        if !write_frame(&mut stream, &hello) {
            return Err("cannot talk to host".into());
        }
        // The host's verdict comes first. A host of protocol 1 sends `SESSION` instead.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let answer = read_frame(&mut stream);
        let _ = stream.set_read_timeout(None);
        match answer.as_deref().and_then(|a| a.split_first()) {
            Some((&WELCOME, _)) => {}
            Some((&REFUSE, why)) => return Err(format!("{REFUSED}{}", get_str(why, &mut 0))),
            Some(_) => return Err(format!("{REFUSED}the host runs an older protocol (this is {PROTOCOL})")),
            None => return Err("the host did not answer".into()),
        }
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        let _ = reader.set_read_timeout(Some(relayed::SILENCE));
        let (epoch, reads) = {
            let mut c = self.core.lock().unwrap();
            c.joined = true;
            c.initial_sync = true;
            c.session = info.clone();
            c.host_stream = Some(stream);
            (c.relay.epoch, c.readers.clone())
        };
        relayed::keep_alive(&self.core, epoch);
        if relayed {
            self.joined_relayed();
        }
        let (core, tx, reads) = (self.core.clone(), self.tx.clone(), reads);
        thread::spawn(move || {
            client_reader(reader, core, tx, epoch);
            drop(reads);
        });
        Ok(())
    }

    /// Registers a local player; blocks briefly when a host has to assign the id.
    pub fn create_player(&self, name: &str) -> Result<u32, String> {
        let hosting = self.core.lock().unwrap().hosting;
        if hosting {
            let mut c = self.core.lock().unwrap();
            let id = c.next_id;
            c.next_id += 1;
            c.players.push((id, name.to_string(), true));
            let mut f = vec![PLAYER_ADD];
            f.extend_from_slice(&id.to_le_bytes());
            put_str(&mut f, name);
            broadcast(&mut c, &f, None);
            return Ok(id);
        }
        let (tx, rx) = channel();
        {
            let mut c = self.core.lock().unwrap();
            c.assigned = Some(tx);
            let mut f = vec![REQ_PLAYER];
            put_str(&mut f, name);
            let ok = c.host_stream.as_mut().is_some_and(|s| write_frame(s, &f));
            if !ok {
                return Err("not connected".into());
            }
        }
        let id = rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "host did not answer".to_string())?;
        self.core.lock().unwrap().players.push((id, name.to_string(), true));
        Ok(id)
    }

    pub fn players(&self) -> Vec<(u32, String, bool)> {
        self.core.lock().unwrap().players.clone()
    }

    pub fn session(&self) -> SessionInfo {
        described(&self.core.lock().unwrap())
    }

    /// Sends application data; `to == 0` means everyone else.
    pub fn send(&self, from: u32, to: u32, data: &[u8]) {
        let mut f = vec![DATA];
        f.extend_from_slice(&from.to_le_bytes());
        f.extend_from_slice(&to.to_le_bytes());
        f.extend_from_slice(data);
        let mut c = self.core.lock().unwrap();
        if c.hosting {
            if to == 0 {
                broadcast(&mut c, &f, None);
            } else if let Some(conn) = conn_of_player(&c, to)
                && let Some(cn) = c.conns.get_mut(&conn)
            {
                write_frame(&mut cn.stream, &f);
            }
        } else if let Some(s) = c.host_stream.as_mut() {
            write_frame(s, &f);
        }
    }

    pub fn destroy_player(&self, id: u32) {
        let mut c = self.core.lock().unwrap();
        c.players.retain(|(i, _, _)| *i != id);
        let mut f = vec![PLAYER_DEL];
        f.extend_from_slice(&id.to_le_bytes());
        if c.hosting {
            broadcast(&mut c, &f, None);
        } else if let Some(s) = c.host_stream.as_mut() {
            write_frame(s, &f);
        }
    }

    /// Public `ip:port` once UPnP has opened the router, if it did.
    pub fn public_address(&self) -> Option<String> {
        self.core.lock().unwrap().public.clone()
    }

    /// Stops the discovery answer thread and waits until it has gone and released its socket.
    fn stop_responder(&self) {
        let taken = self.core.lock().unwrap().responder.take();
        if let Some((stop, udp_port, handle)) = taken {
            stop.store(true, Ordering::SeqCst);
            // Wake the thread out of its read; the byte is not a discovery request, so nothing answers it.
            if let Ok(wake) = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)) {
                let _ = wake.send_to(&[0], (Ipv4Addr::LOCALHOST, udp_port));
            }
            let _ = handle.join();
        }
    }

    /// Ends the session. What was sent before still arrives: each side ends its own direction only, and what comes in
    /// is read, and dropped, until the other has done so too, or for [`LINGER`]. (A connection closed with bytes that
    /// nobody read is torn down, and what is on its way with it.)
    pub fn close(&self) {
        self.stop_responder();
        let mut c = self.core.lock().unwrap();
        if let Some(m) = c.upnp.take() {
            crate::upnp::unmap(&m);
        }
        c.public = None;
        c.relay.reset();
        c.hosting = false;
        c.joined = false;
        c.players.clear();
        let mut ending: Vec<TcpStream> = c.conns.drain().map(|(_, cn)| cn.stream).collect();
        ending.extend(c.host_stream.take());
        c.next_id = 1;
        drop(c);
        if ending.is_empty() {
            return;
        }
        for s in &ending {
            let _ = s.shutdown(std::net::Shutdown::Write);
        }
        thread::spawn(move || {
            thread::sleep(LINGER);
            for s in ending {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        });
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.close();
        // The program may end now, and its connections with it.
        let t0 = Instant::now();
        while Arc::strong_count(&self.core.lock().unwrap().readers) > 1 && t0.elapsed() < LINGER {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn conn_of_player(c: &Core, player: u32) -> Option<u32> {
    c.conns.iter().find(|(_, cn)| cn.players.contains(&player)).map(|(id, _)| *id)
}

/// Sends a frame to every connection except `skip`.
fn broadcast(c: &mut Core, frame: &[u8], skip: Option<u32>) {
    for (id, cn) in c.conns.iter_mut() {
        if Some(*id) != skip {
            write_frame(&mut cn.stream, frame);
        }
    }
}

/// The host's frame with what `from` wrote.
fn chat_frame(from: u32, text: &[u8]) -> Vec<u8> {
    let mut f = vec![CHAT];
    f.extend_from_slice(&from.to_le_bytes());
    f.extend_from_slice(text);
    f
}

/// Why the host refuses a peer's `HELLO`, if it does.
fn hello_refusal(hello: &[u8], ours: &Identity) -> Option<String> {
    if hello.first() != Some(&HELLO) {
        return Some("not a hello".into());
    }
    match hello.get(1) {
        Some(&PROTOCOL) => {}
        v => return Some(format!("protocol {} (the host's is {PROTOCOL})", v.copied().unwrap_or(0))),
    }
    let mut p = 2;
    let _name = get_str(hello, &mut p);
    ours.refusal(&Identity::decode(hello, &mut p))
}

/// Our session as others see it: with its players.
fn described(c: &Core) -> SessionInfo {
    let players = c.players.iter().map(|(i, n, _)| (*i, n.clone())).collect();
    SessionInfo { players, ..c.session.clone() }
}

fn serve_client(mut stream: TcpStream, core: Arc<Mutex<Core>>, tx: Sender<Event>, relayed: bool) {
    let hello = loop {
        let Some(f) = read_frame_up_to(&mut stream, SMALL_FRAME) else { return };
        if !relayed || f != [relayed::INFO] {
            break f;
        }
        let mut answer = vec![SESSION];
        answer.extend(encode_session(&described(&core.lock().unwrap()), 0));
        if !write_frame(&mut stream, &answer) {
            return;
        }
    };
    let ours = core.lock().unwrap().identity.clone();
    if let Some(why) = hello_refusal(&hello, &ours) {
        eprintln!("[net] refused a player: {why}");
        let mut f = vec![REFUSE];
        put_str(&mut f, &why);
        write_frame(&mut stream, &f);
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    }
    let (conn_id, _reads) = {
        let mut c = core.lock().unwrap();
        let id = c.next_conn;
        c.next_conn += 1;
        let Ok(writer) = stream.try_clone() else { return };
        let _ = stream.set_read_timeout(Some(relayed::SILENCE));
        // Tell the newcomer it may join, the session and who is already in it.
        let mut w = writer.try_clone().unwrap();
        write_frame(&mut w, &[WELCOME]);
        let mut f = vec![SESSION];
        f.extend(encode_session(&described(&c), 0));
        write_frame(&mut w, &f);
        for (pid, name, _) in &c.players {
            let mut f = vec![PLAYER_ADD];
            f.extend_from_slice(&pid.to_le_bytes());
            put_str(&mut f, name);
            write_frame(&mut w, &f);
        }
        c.conns.insert(id, Conn { stream: writer, players: Vec::new(), round_trips: VecDeque::new() });
        (id, c.readers.clone())
    };
    let mut chatty = chat::Rate::new(chat::RECEIVER, Instant::now());
    while let Some(f) = read_frame(&mut stream) {
        let Some((&kind, body)) = f.split_first() else { continue };
        let mut c = core.lock().unwrap();
        if !c.conns.contains_key(&conn_id) {
            // We have closed the session, and only read on ([`Net::close`]).
            continue;
        }
        match kind {
            REQ_PLAYER => {
                let mut p = 0;
                let name = get_str(body, &mut p);
                let id = c.next_id;
                c.next_id += 1;
                c.players.push((id, name.clone(), false));
                if let Some(cn) = c.conns.get_mut(&conn_id) {
                    cn.players.push(id);
                    let mut a = vec![PLAYER_ASSIGN];
                    a.extend_from_slice(&id.to_le_bytes());
                    write_frame(&mut cn.stream, &a);
                }
                let mut add = vec![PLAYER_ADD];
                add.extend_from_slice(&id.to_le_bytes());
                put_str(&mut add, &name);
                broadcast(&mut c, &add, Some(conn_id));
                let _ = tx.send(Event::PlayerAdd { id, name });
            }
            PLAYER_DEL => {
                let mut p = 0;
                let id = get_u32(body, &mut p);
                remove_player(&mut c, &tx, id, Some(conn_id));
            }
            PONG => {
                let sent = body.try_into().ok().map(|b| Duration::from_micros(u64::from_le_bytes(b)));
                let took = sent.and_then(|s| c.began.elapsed().checked_sub(s));
                if let (Some(took), Some(cn)) = (took, c.conns.get_mut(&conn_id)) {
                    cn.round_trips.push_back(took);
                    while cn.round_trips.len() > ROUND_TRIPS {
                        cn.round_trips.pop_front();
                    }
                }
            }
            SYNC => {
                let _ = tx.send(Event::Sync { from: conn_id, data: body.to_vec() });
            }
            CHAT => {
                let from = c.conns.get(&conn_id).and_then(|cn| cn.players.first().copied());
                if let Some(from) = from.filter(|_| chat::fits(body) && chatty.take(Instant::now())) {
                    broadcast(&mut c, &chat_frame(from, body), Some(conn_id));
                    let _ = tx.send(Event::Chat { from, text: body.to_vec() });
                }
            }
            DATA => {
                let mut p = 0;
                let (from, to) = (get_u32(body, &mut p), get_u32(body, &mut p));
                let data = body[p.min(body.len())..].to_vec();
                if to == 0 {
                    broadcast(&mut c, &f, Some(conn_id));
                    let _ = tx.send(Event::Data { from, to, data });
                } else if let Some(target) = conn_of_player(&c, to) {
                    if let Some(cn) = c.conns.get_mut(&target) {
                        write_frame(&mut cn.stream, &f);
                    }
                } else if c.players.iter().any(|(i, _, local)| *i == to && *local) {
                    let _ = tx.send(Event::Data { from, to, data });
                }
            }
            _ => {}
        }
    }
    // Connection ended: its players leave.
    let mut c = core.lock().unwrap();
    if let Some(cn) = c.conns.remove(&conn_id) {
        for id in cn.players {
            remove_player(&mut c, &tx, id, None);
        }
    }
}

fn remove_player(c: &mut Core, tx: &Sender<Event>, id: u32, skip: Option<u32>) {
    if !c.players.iter().any(|(i, _, _)| *i == id) {
        return;
    }
    c.players.retain(|(i, _, _)| *i != id);
    let mut f = vec![PLAYER_DEL];
    f.extend_from_slice(&id.to_le_bytes());
    broadcast(c, &f, skip);
    let _ = tx.send(Event::PlayerDel { id });
}

fn client_reader(mut stream: TcpStream, core: Arc<Mutex<Core>>, tx: Sender<Event>, epoch: u64) {
    while let Some(f) = read_frame(&mut stream) {
        let Some((&kind, body)) = f.split_first() else { continue };
        if !relayed::current(&core, epoch) {
            // We have left, and only read on ([`Net::close`]).
            continue;
        }
        match kind {
            SESSION => {
                if let Some((s, _)) = decode_session(body) {
                    let mut c = core.lock().unwrap();
                    let addr = c.session.addr;
                    c.session = s;
                    c.session.addr = addr;
                }
            }
            PLAYER_ADD => {
                let mut p = 0;
                let id = get_u32(body, &mut p);
                let name = get_str(body, &mut p);
                let announce = {
                    let mut c = core.lock().unwrap();
                    c.players.push((id, name.clone(), false));
                    !c.initial_sync
                };
                if announce {
                    let _ = tx.send(Event::PlayerAdd { id, name });
                }
            }
            PLAYER_DEL => {
                let mut p = 0;
                let id = get_u32(body, &mut p);
                core.lock().unwrap().players.retain(|(i, _, _)| *i != id);
                let _ = tx.send(Event::PlayerDel { id });
            }
            PLAYER_ASSIGN => {
                let mut p = 0;
                let id = get_u32(body, &mut p);
                let mut c = core.lock().unwrap();
                c.initial_sync = false;
                if let Some(s) = c.assigned.take() {
                    let _ = s.send(id);
                }
            }
            DATA => {
                let mut p = 0;
                let (from, to) = (get_u32(body, &mut p), get_u32(body, &mut p));
                let _ = tx.send(Event::Data { from, to, data: body[p.min(body.len())..].to_vec() });
            }
            PING => {
                let mut answer = f.clone();
                answer[0] = PONG;
                if let Some(s) = core.lock().unwrap().host_stream.as_mut() {
                    write_frame(s, &answer);
                }
            }
            SYNC => {
                let _ = tx.send(Event::Sync { from: 0, data: body.to_vec() });
            }
            CHAT => {
                if let Some((from, text)) = body.split_first_chunk().filter(|(_, text)| chat::fits(text)) {
                    let _ = tx.send(Event::Chat { from: u32::from_le_bytes(*from), text: text.to_vec() });
                }
            }
            _ => {}
        }
    }
    // Also when it only fell silent: the relay and the host learn it now.
    let _ = stream.shutdown(std::net::Shutdown::Both);
    let mut c = core.lock().unwrap();
    if c.relay.epoch == epoch {
        c.joined = false;
        let _ = tx.send(Event::SessionLost);
    }
}

/// Tests that host a session or run LAN discovery take this lock (each also uses its own port).
#[cfg(test)]
pub static NET_TEST_LOCK: Mutex<()> = Mutex::new(());

/// A UDP port that is free right now, for tests that host or discover on their own port.
#[cfg(test)]
pub fn free_port() -> u16 {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| s.local_addr()).map_or(PORT + 1, |a| a.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_and_integers_decode_defensively() {
        let mut out = Vec::new();
        put_str(&mut out, "alice");
        put_str(&mut out, &"x".repeat(300));
        let mut p = 0;
        assert_eq!(get_str(&out, &mut p), "alice");
        assert_eq!(get_str(&out, &mut p).len(), 255, "long names are cut to 255 bytes");
        // Reading past the end yields empty/zero values instead of panicking.
        assert_eq!(get_str(&out, &mut p), "");
        assert_eq!(get_u32(&[1, 2], &mut 0), 0);
        let mut p = 0;
        assert_eq!(get_u32(&[1, 0, 0, 0, 9], &mut p), 1);
        assert_eq!(p, 4);
    }

    #[test]
    fn session_description_round_trips() {
        let s = SessionInfo {
            guid: [1; 16],
            app_guid: [2; 16],
            name: "Sess\u{e3}o".into(),
            max_players: 4,
            flags: 0x20,
            players: vec![(7, "ana".into()), (9, "bo".into())],
            addr: None,
        };
        let bytes = encode_session(&s, 4242);
        let (d, port) = decode_session(&bytes).unwrap();
        assert_eq!(port, 4242);
        assert_eq!((d.guid, d.app_guid, d.max_players, d.flags), ([1; 16], [2; 16], 4, 0x20));
        assert_eq!(d.players, s.players);
        assert!(decode_session(&bytes[..20]).is_none());
        let mut cut = bytes.clone();
        cut.truncate(32 + 1 + s.name.len() + 8);
        assert!(decode_session(&cut).is_none(), "no port or player count");
    }

    #[test]
    fn frames_are_length_prefixed_and_bounded() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut b, _) = l.accept().unwrap();
        assert!(write_frame(&mut a, b"hello"));
        assert!(write_frame(&mut a, b""));
        assert_eq!(read_frame(&mut b), Some(b"hello".to_vec()));
        assert_eq!(read_frame(&mut b), Some(Vec::new()));
        // An absurd length is refused rather than allocated.
        a.write_all(&((MAX_FRAME as u32) + 1).to_le_bytes()).unwrap();
        assert_eq!(read_frame(&mut b), None);
        // A closed peer ends the stream.
        drop(a);
        assert_eq!(read_frame(&mut b), None);
    }

    #[test]
    fn a_fresh_net_has_no_session_or_players() {
        let _serial = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let n = Net::new();
        assert!(n.players().is_empty());
        assert!(n.sessions().is_empty());
        assert!(n.public_address().is_none());
        assert!(n.session_by_guid(&[0; 16]).is_none());
        assert!(n.create_player("x").is_err(), "no session to join or host");
        n.send(1, 2, b"nobody listens");
        n.destroy_player(99);
        n.close();
    }

    /// A host and a client on loopback: players appear on both sides and data flows both ways.
    #[test]
    fn host_and_client_exchange_messages() {
        let _serial = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: every test that touches the environment sets the same constant value; nothing in this
        // test binary calls into C code that reads the environment concurrently.
        unsafe { std::env::set_var("RL_NO_UPNP", "1") };
        let host = Net::with_port(free_port());
        host.host(SessionInfo { name: "test".into(), max_players: 4, ..Default::default() }).unwrap();
        let host_player = host.create_player("alice").unwrap();

        let client = Net::new();
        let port = host.listen_port();
        let info = SessionInfo {
            guid: host.session().guid,
            addr: Some(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)),
            ..Default::default()
        };
        client.join(&info).unwrap();
        let client_player = client.create_player("bob").unwrap();
        assert_ne!(host_player, client_player);

        // The host learns about bob, the client about alice.
        let ev = host.rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(ev, Event::PlayerAdd { ref name, .. } if name == "bob"), "{ev:?}");
        // Players present at join time arrive in the initial sync: listed, not announced as events.
        assert!(client.players().iter().any(|(_, n, _)| n == "alice"), "{:?}", client.players());

        // Asked, the peer answers by itself.
        assert_eq!(host.round_trips(), [vec![]]);
        host.ping();
        let t0 = Instant::now();
        while host.round_trips()[0].is_empty() && t0.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(host.round_trips()[0].iter().all(|t| *t < Duration::from_secs(2)));
        assert_eq!(host.round_trips()[0].len(), 1);
        client.ping();
        assert!(client.round_trips().is_empty(), "only the host asks");

        client.send(client_player, 0, b"hello");
        let ev = host.rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(ev, Event::Data { ref data, .. } if data == b"hello"), "{ev:?}");
        host.send(host_player, 0, b"world");
        let ev = client.rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(ev, Event::Data { ref data, .. } if data == b"world"), "{ev:?}");
        // What was sent before the end arrives, though the other keeps sending meanwhile; then the end, once.
        for i in 0..500u32 {
            client.send(client_player, 0, &[0; 3000]);
            host.send(host_player, 0, &i.to_le_bytes());
        }
        host.close();
        assert!(host.players().is_empty());
        for i in 0..500u32 {
            let ev = client.rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(matches!(ev, Event::Data { ref data, .. } if *data == i.to_le_bytes()), "{i}: {ev:?}");
        }
        assert!(matches!(client.rx.recv_timeout(Duration::from_secs(2)), Ok(Event::SessionLost)));
        // Nothing of the old session comes after the end, on either side, and the program need not wait long.
        while host.rx.try_recv().is_ok() {}
        client.close();
        let t0 = Instant::now();
        drop(client);
        assert!(t0.elapsed() < LINGER, "{:?}", t0.elapsed());
        thread::sleep(Duration::from_millis(50));
        assert!(host.rx.try_recv().is_err());
    }

    /// On loopback: the session is found on 127.0.0.1 with no broadcast and no `RL_JOIN`, its id is
    /// fixed, and the host listens on 127.0.0.1 only.
    #[test]
    fn loopback_hosts_and_discovers_on_127_0_0_1_only() {
        let _serial = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: as in the tests above.
        unsafe { std::env::set_var("RL_NO_UPNP", "1") };
        let port = free_port();
        let host = Net::loopback_on(port);
        host.host(SessionInfo { name: "pair".into(), max_players: 2, ..Default::default() }).unwrap();
        assert_eq!(host.session().guid, *b"rl loopback sess");
        assert_eq!(host.reachable_ip(), Some(Ipv4Addr::LOCALHOST.into()));
        let tcp = host.listen_port();
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, tcp)).is_ok());
        if let Some(ip) = Net::local_ip().filter(|ip| !ip.is_loopback()) {
            assert!(
                TcpStream::connect_timeout(&SocketAddr::new(ip, tcp), Duration::from_millis(300)).is_err(),
                "listening on {ip} too"
            );
        }
        let client = Net::loopback_on(port);
        client.start_discovery();
        wait_for("the loopback session", || !client.sessions().is_empty());
        let found = client.sessions().remove(0);
        assert_eq!(found.addr, Some(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), tcp)));
        client.join(&found).unwrap();
        let bob = client.create_player("bob").unwrap();
        wait_for("bob on the host", || host.players().iter().any(|(id, _, _)| *id == bob));
        client.stop_discovery();
        client.close();
        host.close();
    }

    /// Three players on loopback: what one writes reaches the two others, once, under the name of the connection it
    /// came on, whatever the frame says; what is too long, empty or too much is not passed on.
    #[test]
    fn what_a_player_writes_reaches_all_the_others() {
        let _serial = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: as in the tests above.
        unsafe { std::env::set_var("RL_NO_UPNP", "1") };
        let host = Net::loopback_on(free_port());
        host.host(SessionInfo { name: "chat".into(), max_players: 4, ..Default::default() }).unwrap();
        let ana = host.create_player("ana").unwrap();
        let join = |name: &str| {
            let n = Net::loopback_on(1);
            let addr = Some(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), host.listen_port()));
            n.join(&SessionInfo { addr, ..host.session() }).unwrap();
            // Who has no player yet is nobody.
            n.send_chat(b"nobody");
            let id = n.create_player(name).unwrap();
            (n, id)
        };
        let ((bo, bo_id), (eva, eva_id)) = (join("bo"), join("eva"));
        let raw = |n: &Net, f: &[u8]| assert!(write_frame(n.core.lock().unwrap().host_stream.as_mut().unwrap(), f));
        // All that is written until the game's own message comes: the order of a connection is kept.
        let heard = |n: &Net| {
            let mut out = Vec::new();
            loop {
                match n.rx.recv_timeout(Duration::from_secs(5)).expect("the end of what was written") {
                    Event::Chat { from, text } => out.push((from, String::from_utf8(text).unwrap())),
                    Event::Data { .. } => return out,
                    _ => {}
                }
            }
        };
        let said = |from: u32, t: &str| (from, t.to_string());

        host.send_chat(b"ol\x61");
        host.send(ana, 0, b"end");
        assert_eq!((heard(&bo), heard(&eva)), (vec![said(ana, "ola")], vec![said(ana, "ola")]));

        bo.send_chat(b"oi");
        bo.send_chat(&[b'a'; chat::LETTERS + 1]);
        bo.send_chat(b"");
        // A peer that sends what it likes: too long, empty, and in the host's own form, as if from somebody else.
        raw(&bo, &[&[CHAT][..], &[b'b'; chat::LETTERS + 1]].concat());
        raw(&bo, &[CHAT]);
        raw(&bo, &chat_frame(eva_id, b"eu sou eva"));
        bo.send(bo_id, 0, b"end");
        let forged = said(bo_id, &format!("{}eu sou eva", String::from_utf8(eva_id.to_le_bytes().to_vec()).unwrap()));
        let all = vec![said(bo_id, "oi"), forged];
        assert_eq!((heard(&host), heard(&eva)), (all.clone(), all));

        // A flood: the host passes on what an honest player could have sent, and goes on with the game's messages.
        for _ in 0..2000 {
            eva.send_chat(b"spam");
        }
        eva.send(eva_id, 0, b"end");
        let (at_host, at_bo) = (heard(&host).len(), heard(&bo).len());
        assert!((8..12).contains(&at_host) && at_host == at_bo, "{at_host} {at_bo}");
        // From the host too, only what has a length that is allowed.
        for f in [&[CHAT][..], &[CHAT, 1, 0, 0], &chat_frame(ana, b""), &chat_frame(ana, &[b'c'; chat::LETTERS + 1])] {
            broadcast(&mut host.core.lock().unwrap(), f, None);
        }
        host.send(ana, 0, b"end");
        assert_eq!(heard(&bo), []);
        bo.close();
        eva.close();
        host.close();
    }

    fn ident(build: &str, content: u64) -> Identity {
        Identity { build: build.into(), rules: "original".into(), content }
    }

    #[test]
    fn identities_refuse_with_the_first_difference() {
        let a = ident("1", 7);
        assert_eq!(a.refusal(&a.clone()), None);
        assert!(a.refusal(&ident("2", 7)).unwrap().starts_with("another build (host 1, player 2)"));
        let other_rules = Identity { rules: "fixed".into(), ..a.clone() };
        assert!(a.refusal(&other_rules).unwrap().contains("rules profile"));
        // P6-40: fix C40's switch is part of the rules, and the reason names both.
        let fixed = Identity { rules: "fixed".into(), ..a.clone() };
        let off = Identity { rules: "fixed-no-c40".into(), ..a.clone() };
        assert_eq!(fixed.refusal(&off).unwrap(), "another rules profile (host fixed, player fixed-no-c40)");
        assert!(a.refusal(&ident("1", 8)).unwrap().contains("other game files"));
        let mut hello = vec![HELLO, PROTOCOL];
        put_str(&mut hello, "player");
        a.encode(&mut hello);
        assert_eq!(hello_refusal(&hello, &a), None);
        hello[1] = 1;
        assert_eq!(hello_refusal(&hello, &a).unwrap(), format!("protocol 1 (the host's is {PROTOCOL})"));
        assert!(hello_refusal(&[PLAYER_ADD], &a).is_some());
    }

    /// A peer whose identity differs is refused when it joins, with the host's reason; one that
    /// matches joins, and the sync channel carries frames both ways, apart from the game's data.
    #[test]
    fn a_host_refuses_another_build_and_syncs_with_the_same() {
        let _serial = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: as in the tests above.
        unsafe { std::env::set_var("RL_NO_UPNP", "1") };
        let port = free_port();
        let host = Net::loopback_on(port);
        host.set_identity(ident("b1", 5));
        host.host(SessionInfo { name: "sync".into(), max_players: 2, ..Default::default() }).unwrap();
        let alice = host.create_player("alice").unwrap();
        assert!(host.hosting());
        let info = SessionInfo {
            guid: host.session().guid,
            addr: Some(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), host.listen_port())),
            ..Default::default()
        };
        let stranger = Net::loopback_on(port);
        stranger.set_identity(ident("b2", 5));
        let e = stranger.join(&info).unwrap_err();
        assert!(e.starts_with(REFUSED) && e.contains("another build"), "{e}");
        assert!(host.players().iter().all(|(id, _, _)| *id == alice), "a refused peer adds no player");

        let peer = Net::loopback_on(port);
        peer.set_identity(ident("b1", 5));
        peer.join(&info).unwrap();
        assert!(!peer.hosting());
        let bob = peer.create_player("bob").unwrap();
        wait_for("bob", || host.players().iter().any(|(id, _, _)| *id == bob));
        peer.send_sync(b"check");
        let got = (0..200)
            .find_map(|_| match host.rx.recv_timeout(Duration::from_millis(30)) {
                Ok(Event::Sync { from, data }) => Some((from, data)),
                _ => None,
            })
            .expect("the peer's sync frame");
        assert_ne!(got.0, 0, "the host is told the connection");
        assert_eq!(got.1, b"check");
        host.send_sync(b"snapshot");
        let got = (0..200).find_map(|_| match peer.rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Event::Sync { from, data }) => Some((from, data)),
            _ => None,
        });
        assert_eq!(got, Some((0, b"snapshot".to_vec())));
        peer.close();
        stranger.close();
        host.close();
    }

    /// Waits for `f` to hold, up to a few seconds.
    fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
        let t0 = Instant::now();
        while !f() {
            assert!(t0.elapsed() < Duration::from_secs(6), "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn discovery_finds_a_hosted_session_and_departures_are_announced() {
        let _serial = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: every test that touches the environment sets the same constant value; nothing in this
        // test binary calls into C code that reads the environment concurrently.
        unsafe { std::env::set_var("RL_NO_UPNP", "1") };
        let port = free_port();
        let host = Net::with_port(port);
        host.host(SessionInfo {
            name: "LAN game".into(),
            max_players: 3,
            flags: 0x20,
            app_guid: [9; 16],
            ..Default::default()
        })
        .unwrap();
        let alice = host.create_player("alice").unwrap();
        assert_eq!(host.session().name, "LAN game");
        assert_ne!(host.session().guid, [0; 16], "a session id is made up when the game gives none");
        assert!(host.players().iter().any(|(id, n, local)| *id == alice && n == "alice" && *local));

        let client = Net::with_port(port);
        client.add_host("127.0.0.1");
        client.add_host("127.0.0.1");
        client.add_host("  ");
        assert_eq!(client.core.lock().unwrap().extra_hosts, ["127.0.0.1"], "duplicates and blanks are ignored");
        client.start_discovery();
        client.start_discovery(); // a second call does not start another probe
        wait_for("the session to be discovered", || !client.sessions().is_empty());
        let found = client.sessions().remove(0);
        assert_eq!(
            (found.name.as_str(), found.max_players, found.flags, found.app_guid),
            ("LAN game", 3, 0x20, [9; 16])
        );
        assert_eq!(found.players, [(alice, "alice".to_string())]);
        assert_eq!(client.session_by_guid(&found.guid).map(|s| s.name), Some("LAN game".into()));

        client.join(&found).unwrap();
        wait_for("the host's session details", || client.session().name == "LAN game");
        let bob = client.create_player("bob").unwrap();
        wait_for("bob to be listed on the host", || host.players().iter().any(|(id, _, _)| *id == bob));
        // Broadcast (to = 0) from the host reaches the client; a directed message from the client reaches the host.
        host.send(alice, 0, b"to all");
        wait_for("broadcast", || matches!(client.rx.try_recv(), Ok(Event::Data { ref data, .. }) if data == b"to all"));
        client.send(bob, alice, b"to alice");
        wait_for(
            "directed message",
            || matches!(host.rx.try_recv(), Ok(Event::Data { to, ref data, .. }) if to == alice && data == b"to alice"),
        );
        // Leaving removes the player on the host, and the host's players are announced as gone to others.
        client.destroy_player(bob);
        wait_for("bob to leave", || !host.players().iter().any(|(id, _, _)| *id == bob));
        let bob2 = client.create_player("bob2").unwrap();
        wait_for("bob2", || host.players().iter().any(|(id, _, _)| *id == bob2));
        client.close();
        wait_for("bob2's disconnect", || !host.players().iter().any(|(id, _, _)| *id == bob2));
        client.stop_discovery();
        assert!(!client.core.lock().unwrap().discovering);
        host.close();
    }
}
