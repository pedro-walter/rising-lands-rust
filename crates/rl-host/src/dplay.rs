//! DirectPlay on the host: the calls the game makes on an `IDirectPlay` object, one trait method per
//! DirectPlay method ([`DirectPlay`]), and their implementation ([`Host`]) over a [`Network`]. The
//! guest's COM stubs in `rl-hybrid` use the same [`Host`], so a port and the original see the same
//! answers.
//!
//! The game uses a small part of DirectPlay: provider, session and player enumeration, opening and
//! closing a session, its own player, sending and receiving, and the system messages for players
//! coming and going. An enumeration answers a plain list: the guest-memory records and the guest
//! callbacks stay with the caller. What a method writes through a pointer argument is returned, and
//! the caller writes it.
//!
//! The network is [`Net`] (TCP, fix F08), or [`Offline`] (no sockets) in a lockstep run, so that a
//! recording does not depend on the LAN.

use crate::com::{Guest, Interface};
use crate::heap::Heap;
use rl_mem::Mem;
pub use rl_net::net::{Event, Net, SessionInfo};
use rl_net::relay::Why;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// `DP_OK`.
pub const DP_OK: u32 = 0;
/// `DPERR_BUFFERTOOSMALL`.
pub const DPERR_BUFFERTOOSMALL: u32 = 0x8877_001e;
/// `DPERR_NOMESSAGES`.
pub const DPERR_NOMESSAGES: u32 = 0x8877_00be;
/// `DPERR_GENERIC` (`E_FAIL`).
pub const DPERR_GENERIC: u32 = 0x8000_4005;

/// `Open`'s flag to create a session rather than join one (`DPOPEN_CREATE`).
pub const OPEN_CREATE: u32 = 2;
/// `Receive`'s flag to leave the message in the queue (`DPRECEIVE_PEEK`), as the host has always
/// read it.
const RECEIVE_PEEK: u32 = 0x20;
/// The system messages the game knows (the first dword of a message from player 0):
/// `DPSYS_CREATEPLAYERORGROUP`, `DPSYS_DESTROYPLAYERORGROUP`, `DPSYS_SESSIONLOST`, `DPSYS_HOST`.
const SYS_CREATE_PLAYER: u32 = 3;
const SYS_DESTROY_PLAYER: u32 = 5;
const SYS_SESSION_LOST: u32 = 0x31;
const SYS_HOST: u32 = 0x101;
/// The size of a `DPMSG_CREATEPLAYERORGROUP`; the player's name follows it.
const CREATE_PLAYER_SIZE: usize = 48;
/// The size of a `DPSESSIONDESC2`; the session's name follows it.
const SESSION_DESC_SIZE: u32 = 80;

pub static DPLAY: Interface = Interface {
    name: "IDirectPlay",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("AddPlayerToGroup", 3),
        ("Close", 1),
        ("CreateGroup", 6),
        ("CreatePlayer", 7),
        ("DeletePlayerFromGroup", 3),
        ("DestroyGroup", 2),
        ("DestroyPlayer", 2),
        ("EnumGroupPlayers", 6),
        ("EnumGroups", 5),
        ("EnumPlayers", 5),
        ("EnumSessions", 6),
        ("GetCaps", 3),
        ("GetGroupData", 5),
        ("GetGroupName", 4),
        ("GetMessageCount", 3),
        ("GetPlayerAddress", 4),
        ("GetPlayerCaps", 4),
        ("GetPlayerData", 5),
        ("GetPlayerName", 4),
        ("GetSessionDesc", 3),
        ("Initialize", 2),
        ("Open", 3),
        ("Receive", 6),
        ("Send", 6),
        ("SetGroupData", 5),
        ("SetGroupName", 4),
        ("SetPlayerData", 5),
        ("SetPlayerName", 4),
        ("SetSessionDesc", 3),
        // IDirectPlay3
        ("AddGroupToGroup", 3),
        ("CreateGroupInGroup", 7),
        ("DeleteGroupFromGroup", 3),
        ("EnumConnections", 5),
        ("EnumGroupsInGroup", 6),
        ("GetGroupConnectionSettings", 5),
        ("InitializeConnection", 3),
        ("SecureOpen", 4),
        ("SendChatMessage", 5),
        ("SetGroupConnectionSettings", 4),
        ("StartSession", 4),
        ("GetGroupFlags", 3),
        ("GetGroupParent", 3),
        ("GetPlayerAccount", 5),
        ("GetPlayerFlags", 3),
    ],
};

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

/// What the service asks of the network: [`Net`], [`Offline`] or a test's. A method left out answers
/// as with no session open.
pub trait Network {
    fn start_discovery(&self) {}
    /// The sessions heard from lately.
    fn sessions(&self) -> Vec<SessionInfo>;
    fn session_by_guid(&self, guid: &[u8; 16]) -> Option<SessionInfo> {
        self.sessions().into_iter().find(|s| &s.guid == guid)
    }
    /// All known players of our session: (id, name, is local).
    fn players(&self) -> Vec<(u32, String, bool)>;
    /// How long the first `EnumSessions` waits for a discovery reply.
    fn discovery_wait(&self) -> Duration {
        Duration::ZERO
    }
    /// Changes the rules this copy tells and checks ([`rl_net::net::Identity::rules`], P6-40).
    fn set_identity_rules(&self, _rules: &str) {}
    /// Adds an address to look for sessions at.
    fn add_host(&self, _host: &str) {}
    /// Opens a session of our own.
    fn host(&self, _session: SessionInfo) -> Result<(), String> {
        Err("no network".into())
    }
    /// Joins a session of [`Network::sessions`].
    fn join(&self, _session: &SessionInfo) -> Result<(), String> {
        Err("no network".into())
    }
    /// The session we are in.
    fn session(&self) -> SessionInfo {
        SessionInfo::default()
    }
    fn create_player(&self, _name: &str) -> Result<u32, String> {
        Err("not connected".into())
    }
    fn destroy_player(&self, _id: u32) {}
    /// Sends `data` to player `to`, or to everyone else when it is 0.
    fn send(&self, _from: u32, _to: u32, _data: &[u8]) {}
    fn close(&self) {}
    /// What arrived, in order.
    fn next_event(&self) -> Option<Event> {
        None
    }
    /// [`Network::next_event`], waiting up to `wait` for one.
    fn next_event_within(&self, wait: Duration) -> Option<Event> {
        self.next_event().or_else(|| {
            std::thread::sleep(wait);
            self.next_event()
        })
    }
    /// Asks every connection for an answer, from which [`Network::round_trips`] come (fix C55; the host).
    fn ping(&self) {}
    /// The last round trips of each connection, the oldest first.
    fn round_trips(&self) -> Vec<Vec<Duration>> {
        Vec::new()
    }
    /// The address other machines on the LAN reach us at.
    fn local_address(&self) -> Option<String> {
        None
    }
    /// Our `ip:port` on the Internet, once the router has opened it.
    fn public_address(&self) -> Option<String> {
        None
    }
    /// Sets the address of the relay server from the player's options (P6-50).
    fn set_relay(&self, _address: Option<String>) {}
    /// Whether sessions can be found by a code, over a relay.
    fn has_relay(&self) -> bool {
        false
    }
    /// Whether `text` is such a code, not an address.
    fn is_code(&self, _text: &str) -> bool {
        false
    }
    /// The code of the session we host, once the relay has given one.
    fn relay_code(&self) -> Option<String> {
        None
    }
    /// What went wrong with the relay, once.
    fn relay_trouble(&self) -> Option<Why> {
        None
    }
    /// Whether we host the session.
    fn hosting(&self) -> bool {
        false
    }
    /// A frame of the host's sync channel (MP-02): a peer's to the host, the host's to every peer.
    fn send_sync(&self, _data: &[u8]) {}
    /// What this player writes to all the others (P6-84), in the code page of the game's fonts.
    fn send_chat(&self, _text: &[u8]) {}
}

/// No network, and no sockets: nothing arrives, but a session can be opened here, and stays listed
/// once closed, with the players it had, to be joined. The same calls always answer the same.
#[derive(Debug, Default)]
pub struct Offline(RefCell<OfflineState>);

#[derive(Debug, Default)]
struct OfflineState {
    /// In [`OfflineState::session`].
    open: bool,
    /// The session we are in, or were in last, with all the players it had.
    session: SessionInfo,
    players: Vec<(u32, String, bool)>,
}

impl Network for Offline {
    fn sessions(&self) -> Vec<SessionInfo> {
        let s = self.0.borrow();
        let listed = !s.open && s.session.guid != [0; 16];
        listed.then(|| s.session.clone()).into_iter().collect()
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        self.0.borrow().players.clone()
    }
    fn host(&self, mut session: SessionInfo) -> Result<(), String> {
        if session.guid == [0; 16] {
            session.guid = *b"offline session!";
        }
        *self.0.borrow_mut() = OfflineState { open: true, session, players: Vec::new() };
        Ok(())
    }
    /// The players the session had are in it.
    fn join(&self, _session: &SessionInfo) -> Result<(), String> {
        let s = &mut *self.0.borrow_mut();
        s.open = true;
        s.players = s.session.players.iter().map(|(i, n)| (*i, n.clone(), false)).collect();
        Ok(())
    }
    fn session(&self) -> SessionInfo {
        let s = self.0.borrow();
        let players = s.players.iter().map(|(i, n, _)| (*i, n.clone())).collect();
        SessionInfo { players, ..s.session.clone() }
    }
    fn create_player(&self, name: &str) -> Result<u32, String> {
        let s = &mut *self.0.borrow_mut();
        if !s.open {
            return Err("not connected".into());
        }
        let id = s.session.players.last().map_or(0, |p| p.0) + 1;
        s.session.players.push((id, name.to_string()));
        s.players.push((id, name.to_string(), true));
        Ok(id)
    }
    fn destroy_player(&self, id: u32) {
        self.0.borrow_mut().players.retain(|p| p.0 != id);
    }
    fn close(&self) {
        let mut s = self.0.borrow_mut();
        s.open = false;
        s.players.clear();
    }
}

impl Network for Net {
    fn set_identity_rules(&self, rules: &str) {
        Net::set_identity_rules(self, rules)
    }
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
    fn discovery_wait(&self) -> Duration {
        DISCOVERY_WAIT
    }
    fn add_host(&self, host: &str) {
        Net::add_host(self, host)
    }
    fn host(&self, session: SessionInfo) -> Result<(), String> {
        Net::host(self, session)
    }
    fn join(&self, session: &SessionInfo) -> Result<(), String> {
        Net::join(self, session)
    }
    fn session(&self) -> SessionInfo {
        Net::session(self)
    }
    fn create_player(&self, name: &str) -> Result<u32, String> {
        Net::create_player(self, name)
    }
    fn destroy_player(&self, id: u32) {
        Net::destroy_player(self, id)
    }
    fn send(&self, from: u32, to: u32, data: &[u8]) {
        Net::send(self, from, to, data)
    }
    fn close(&self) {
        Net::close(self)
    }
    fn next_event(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
    fn next_event_within(&self, wait: Duration) -> Option<Event> {
        self.rx.recv_timeout(wait).ok()
    }
    fn ping(&self) {
        Net::ping(self)
    }
    fn round_trips(&self) -> Vec<Vec<Duration>> {
        Net::round_trips(self)
    }
    fn local_address(&self) -> Option<String> {
        Net::reachable_ip(self).map(|ip| ip.to_string())
    }
    fn public_address(&self) -> Option<String> {
        Net::public_address(self)
    }
    fn set_relay(&self, address: Option<String>) {
        Net::set_relay(self, address)
    }
    fn has_relay(&self) -> bool {
        Net::has_relay(self)
    }
    fn is_code(&self, text: &str) -> bool {
        Net::is_code(self, text)
    }
    fn relay_code(&self) -> Option<String> {
        Net::relay_code(self)
    }
    fn relay_trouble(&self) -> Option<Why> {
        Net::relay_trouble(self)
    }
    fn hosting(&self) -> bool {
        Net::hosting(self)
    }
    fn send_sync(&self, data: &[u8]) {
        Net::send_sync(self, data)
    }
    fn send_chat(&self, text: &[u8]) {
        Net::send_chat(self, text)
    }
}

/// A message in the receive queue: what `Receive` answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    /// The sending player, 0 for a system message.
    pub from: u32,
    pub to: u32,
    pub data: Vec<u8>,
}

impl Message {
    /// A system message: `size` bytes, the type first, then `fields` (offset, dword).
    fn system(size: usize, kind: u32, fields: &[(usize, u32)]) -> Message {
        let mut data = vec![0u8; size];
        for &(at, v) in [(0, kind)].iter().chain(fields) {
            data[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        Message { from: 0, to: 0, data }
    }

    /// `DPMSG_CREATEPLAYERORGROUP`: player `id` joined, the session now has `players`.
    pub fn player_joined(id: u32, name: &str, players: u32) -> Message {
        let mut m = Message::system(CREATE_PLAYER_SIZE, SYS_CREATE_PLAYER, &[(4, 1), (8, id), (12, players), (24, 16)]);
        m.data.extend_from_slice(name.as_bytes());
        m.data.push(0);
        m
    }

    /// `DPMSG_DESTROYPLAYERORGROUP`: player `id` left.
    pub fn player_left(id: u32) -> Message {
        Message::system(44, SYS_DESTROY_PLAYER, &[(4, 1), (8, id), (20, 16)])
    }

    /// The player that this message says has left, if it is [`Message::player_left`].
    pub fn left(&self) -> Option<u32> {
        let dword = |at: usize| Some(u32::from_le_bytes(self.data.get(at..at + 4)?.try_into().ok()?));
        (self.from == 0 && dword(0) == Some(SYS_DESTROY_PLAYER)).then(|| dword(8)).flatten()
    }

    /// Whether this is [`Message::session_lost`].
    pub fn is_session_lost(&self) -> bool {
        self.from == 0 && self.data.starts_with(&SYS_SESSION_LOST.to_le_bytes())
    }

    /// `DPMSG_SESSIONLOST`.
    pub fn session_lost() -> Message {
        Message::system(8, SYS_SESSION_LOST, &[])
    }

    /// `DPMSG_HOST`: this machine is the host now.
    pub fn now_host() -> Message {
        Message::system(8, SYS_HOST, &[])
    }

    /// The message as it is in a buffer at `buffer`: a joined player's name is pointed at.
    fn at(&self, buffer: u32) -> Vec<u8> {
        let mut data = self.data.clone();
        if self.from == 0 && data.len() >= CREATE_PLAYER_SIZE && data[..4] == SYS_CREATE_PLAYER.to_le_bytes() {
            let name = buffer.wrapping_add(CREATE_PLAYER_SIZE as u32).to_le_bytes();
            data[32..36].copy_from_slice(&name);
            data[36..40].copy_from_slice(&name);
        }
        data
    }
}

/// What `Receive` answers: its result and, through its pointers, the size of the message (also when
/// the buffer is too small for it) and the message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Received {
    pub result: u32,
    pub size: Option<u32>,
    pub message: Option<Message>,
}

/// A `DPSESSIONDESC2` (80 bytes) for the session `s` written at `at`, followed by its name.
pub fn session_desc(at: u32, s: &SessionInfo) -> Vec<u8> {
    let mut b = vec![0u8; SESSION_DESC_SIZE as usize];
    b[0..4].copy_from_slice(&SESSION_DESC_SIZE.to_le_bytes());
    b[4..8].copy_from_slice(&s.flags.to_le_bytes());
    b[8..24].copy_from_slice(&s.guid);
    b[24..40].copy_from_slice(&s.app_guid);
    b[40..44].copy_from_slice(&s.max_players.to_le_bytes());
    b[44..48].copy_from_slice(&(s.players.len() as u32).to_le_bytes());
    b[48..52].copy_from_slice(&at.wrapping_add(SESSION_DESC_SIZE).to_le_bytes());
    b.extend_from_slice(s.name.as_bytes());
    b.push(0);
    b
}

/// A `DPNAME` (16 bytes) written at `at`, the short name following it.
pub fn player_name(at: u32, name: &str) -> Vec<u8> {
    let mut b = vec![0u8; 16];
    b[0..4].copy_from_slice(&16u32.to_le_bytes());
    b[8..12].copy_from_slice(&at.wrapping_add(16).to_le_bytes());
    b.extend_from_slice(name.as_bytes());
    b.push(0);
    b
}

/// The DirectPlay calls a port makes, with the method's own arguments (what they point at already
/// read from guest memory) and its own result.
pub trait DirectPlay {
    /// `DirectPlayCreate(&provider, &object, NULL)`: the result and the object.
    fn create(&mut self, heap: &mut Heap) -> (u32, u32);
    /// `DirectPlayEnumerate`'s providers, in callback order.
    fn providers(&mut self) -> Vec<Provider>;
    /// `IDirectPlay::QueryInterface(&iid, &object)`: the result and the new object.
    fn query_interface(&mut self, heap: &mut Heap, object: u32) -> (u32, u32);
    /// `Release()`: the references left.
    fn release(&mut self, object: u32) -> u32;
    /// `EnumSessions`'s sessions of application `app` (all when zero), in callback order. Asking the
    /// user for a host's address (nobody answered on the LAN) is the service's business.
    fn enum_sessions(&mut self, object: u32, app: [u8; 16]) -> Vec<SessionInfo>;
    /// `EnumPlayers`'s players (id, name) of the discovered session `session`, or of our own
    /// session when `None`.
    fn enum_players(&mut self, object: u32, session: Option<&[u8; 16]>) -> Vec<(u32, String)>;
    /// `Open(&session, flags)`: creates the session ([`OPEN_CREATE`], or no flag) or joins it.
    fn open(&mut self, object: u32, session: SessionInfo, flags: u32) -> u32;
    /// `Close()`.
    fn close(&mut self, object: u32) -> u32;
    /// `CreatePlayer(&id, &name, NULL, NULL, 0, 0)`: the result and the id, which is written only
    /// when the result is [`DP_OK`].
    fn create_player(&mut self, object: u32, name: &str) -> (u32, u32);
    /// `DestroyPlayer(id)`.
    fn destroy_player(&mut self, object: u32, id: u32) -> u32;
    /// `GetSessionDesc(buffer, &size)` with `size` bytes at `buffer`: the result, the size needed
    /// and what is written at `buffer` (nothing when it does not fit).
    fn get_session_desc(&mut self, object: u32, buffer: u32, size: u32) -> (u32, u32, Vec<u8>);
    /// `Send(from, to, flags, data, size)`; nobody is told when it does not arrive.
    fn send(&mut self, object: u32, from: u32, to: u32, flags: u32, data: &[u8]) -> u32;
    /// `Receive(&from, &to, flags, buffer, &size)` with `size` bytes at `buffer`.
    fn receive(&mut self, object: u32, flags: u32, buffer: u32, size: u32) -> Received;
    /// The next message as it came, without the guest's memory, waiting up to `wait` for one (fix C55).
    fn next_message(&mut self, _wait: Duration) -> Option<Message> {
        None
    }
}

/// What the service asks of the player.
pub trait Ui {
    /// A short message.
    fn toast(&mut self, text: String);
    /// No session was found: ask for the host's address.
    fn ask_host_address(&mut self);
}

/// Nobody to ask (tests).
impl Ui for () {
    fn toast(&mut self, _text: String) {}
    fn ask_host_address(&mut self) {}
}

/// The state of DirectPlay: the network and the messages not received yet.
pub struct Objects {
    pub net: Box<dyn Network>,
    pub queue: VecDeque<Message>,
    /// Already asked the user for a host address for this join screen (cleared by `Close`).
    pub asked_host: bool,
    /// The public address was already announced to the user.
    pub announced_public: bool,
    /// What arrived on the sync channel (MP-02), in order, for the host's netsync: (from, data).
    pub sync: VecDeque<(u32, Vec<u8>)>,
    /// What other players wrote (P6-84), in order, for the host's panel: (player, text). At most [`CHAT_WAITING`].
    pub chat: VecDeque<(u32, Vec<u8>)>,
    /// How long [`DirectPlay::next_message`] waited so far.
    pub waited: Duration,
}

/// How many messages of the chat wait for a run that shows none: the oldest go.
const CHAT_WAITING: usize = 32;

impl Objects {
    pub fn new(net: impl Network + 'static) -> Objects {
        Objects {
            net: Box::new(net),
            queue: VecDeque::new(),
            asked_host: false,
            announced_public: false,
            sync: VecDeque::new(),
            chat: VecDeque::new(),
            waited: Duration::ZERO,
        }
    }

    /// Moves what arrived from the network to the receive queue, and the sync channel's frames to
    /// [`Objects::sync`]: everything the game receives later than a sync frame was sent later.
    pub fn pump(&mut self) {
        while let Some(event) = self.net.next_event() {
            self.arrived(event);
        }
    }

    /// Whether word that the session is lost has come and is not received yet: nothing comes after it.
    pub fn is_lost(&self) -> bool {
        self.queue.iter().any(Message::is_session_lost)
    }

    fn arrived(&mut self, event: Event) {
        let m = match event {
            Event::PlayerAdd { id, name } => Message::player_joined(id, &name, self.net.players().len() as u32),
            Event::PlayerDel { id } => Message::player_left(id),
            Event::Data { from, to, data } => Message { from, to, data },
            Event::SessionLost => Message::session_lost(),
            Event::Sync { from, data } => {
                self.sync.push_back((from, data));
                return;
            }
            Event::Chat { from, text } => {
                if self.chat.len() == CHAT_WAITING {
                    self.chat.pop_front();
                }
                self.chat.push_back((from, text));
                return;
            }
        };
        self.queue.push_back(m);
    }
}

/// On [`Offline`].
impl Default for Objects {
    fn default() -> Self {
        Objects::new(Offline::default())
    }
}

/// [`DirectPlay`] on the host.
pub struct Host<'a, M: Mem> {
    pub objects: &'a mut Objects,
    pub guest: Guest<'a, M>,
    pub ui: &'a mut dyn Ui,
}

impl<M: Mem> Host<'_, M> {
    /// `IDirectPlay::GetMessageCount(0, &count)`: the messages waiting.
    pub fn message_count(&mut self) -> u32 {
        self.objects.pump();
        self.objects.queue.len() as u32
    }

    /// Tells the player what the network has learned: our address on the Internet, trouble with the relay.
    fn tell_news(&mut self) {
        let o = &mut *self.objects;
        if !o.announced_public
            && let Some(p) = o.net.public_address()
        {
            o.announced_public = true;
            self.ui.toast(format!("Endereço público: {p}"));
        }
        if let Some(why) = o.net.relay_trouble() {
            self.ui.toast(relay_toast(why).to_string());
        }
    }
}

/// `RL_NETLOG`: print what is sent and received.
fn log_net() -> bool {
    std::env::var_os("RL_NETLOG").is_some()
}

impl<M: Mem> DirectPlay for Host<'_, M> {
    fn create(&mut self, heap: &mut Heap) -> (u32, u32) {
        (DP_OK, self.guest.new_object(heap, &DPLAY))
    }

    fn providers(&mut self) -> Vec<Provider> {
        providers()
    }

    /// Any interface the game asks for is served by the same object type.
    fn query_interface(&mut self, heap: &mut Heap, _object: u32) -> (u32, u32) {
        (DP_OK, self.guest.new_object(heap, &DPLAY))
    }

    fn release(&mut self, object: u32) -> u32 {
        self.guest.get().table.release(object)
    }

    /// Starts discovery and waits a little for a first reply.
    fn enum_sessions(&mut self, _object: u32, app: [u8; 16]) -> Vec<SessionInfo> {
        let net = &self.objects.net;
        net.start_discovery();
        let t0 = Instant::now();
        while net.sessions().is_empty() && t0.elapsed() < net.discovery_wait() {
            std::thread::sleep(DISCOVERY_POLL);
        }
        let sessions: Vec<SessionInfo> =
            net.sessions().into_iter().filter(|s| app == [0; 16] || s.app_guid == app).collect();
        if let Some(why) = net.relay_trouble() {
            self.ui.toast(relay_toast(why).to_string());
            // Ask again: a code is easily mistyped.
            self.objects.asked_host = false;
        }
        if !sessions.is_empty() {
            self.objects.asked_host = false;
        } else if !std::mem::replace(&mut self.objects.asked_host, true) {
            // Nobody answered on the LAN: let the user type the host's address.
            self.ui.ask_host_address();
        }
        sessions
    }

    /// An unknown session has no players.
    fn enum_players(&mut self, _object: u32, session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
        let net = &self.objects.net;
        match session {
            Some(g) => net.session_by_guid(g).map(|s| s.players).unwrap_or_default(),
            None => net.players().into_iter().map(|(i, n, _)| (i, n)).collect(),
        }
    }

    fn open(&mut self, _object: u32, mut session: SessionInfo, flags: u32) -> u32 {
        let net = &self.objects.net;
        if flags & OPEN_CREATE != 0 || flags == 0 {
            session.max_players = session.max_players.max(2);
            if let Err(e) = net.host(session) {
                eprintln!("[net] cannot host: {e}");
                return DPERR_GENERIC;
            }
            let ip = net.local_address().unwrap_or_else(|| "?".to_string());
            self.ui.toast(format!("Sessão criada - outros jogadores entram com: {ip}"));
            return DP_OK;
        }
        match net.session_by_guid(&session.guid).map(|s| net.join(&s)) {
            Some(Ok(())) => DP_OK,
            Some(Err(e)) => {
                eprintln!("[net] cannot join: {e}");
                // MP-02: the host refused us (another build, rules profile or game files).
                if e.starts_with(rl_net::net::REFUSED) {
                    self.ui.toast(refusal_toast(&e).to_string());
                }
                DPERR_GENERIC
            }
            None => DPERR_GENERIC,
        }
    }

    fn close(&mut self, _object: u32) -> u32 {
        self.objects.asked_host = false;
        self.objects.net.close();
        DP_OK
    }

    fn create_player(&mut self, _object: u32, name: &str) -> (u32, u32) {
        match self.objects.net.create_player(name) {
            Ok(id) => (DP_OK, id),
            Err(e) => {
                eprintln!("[net] CreatePlayer failed: {e}");
                (DPERR_GENERIC, 0)
            }
        }
    }

    fn destroy_player(&mut self, _object: u32, id: u32) -> u32 {
        self.objects.net.destroy_player(id);
        DP_OK
    }

    fn get_session_desc(&mut self, _object: u32, buffer: u32, size: u32) -> (u32, u32, Vec<u8>) {
        let desc = session_desc(buffer, &self.objects.net.session());
        let need = desc.len() as u32;
        if size < need { (DPERR_BUFFERTOOSMALL, need, Vec::new()) } else { (DP_OK, need, desc) }
    }

    fn send(&mut self, _object: u32, from: u32, to: u32, _flags: u32, data: &[u8]) -> u32 {
        if log_net() {
            eprintln!("[net] send from={from} to={to} len={} {:02x?}", data.len(), &data[..data.len().min(24)]);
        }
        self.objects.net.send(from, to, data);
        DP_OK
    }

    fn receive(&mut self, _object: u32, flags: u32, buffer: u32, size: u32) -> Received {
        self.tell_news();
        let o = &mut *self.objects;
        o.pump();
        let Some(m) = o.queue.front() else { return Received { result: DPERR_NOMESSAGES, ..Default::default() } };
        let need = m.data.len() as u32;
        if log_net() {
            eprintln!("[net] receive: next message from={} to={} len={need} buffer={size}", m.from, m.to);
        }
        if size < need {
            return Received { result: DPERR_BUFFERTOOSMALL, size: Some(need), message: None };
        }
        let data = m.at(buffer);
        if log_net() {
            eprintln!("[net] recv from={} to={} len={need} {:02x?}", m.from, m.to, &data[..data.len().min(24)]);
        }
        let message = Some(Message { from: m.from, to: m.to, data });
        if flags & RECEIVE_PEEK == 0 {
            o.queue.pop_front();
        }
        Received { result: DP_OK, size: Some(need), message }
    }

    fn next_message(&mut self, wait: Duration) -> Option<Message> {
        self.tell_news();
        let o = &mut *self.objects;
        o.pump();
        if o.queue.is_empty() && !wait.is_zero() {
            let t0 = Instant::now();
            if let Some(event) = o.net.next_event_within(wait) {
                o.arrived(event);
                o.pump();
            }
            o.waited += t0.elapsed();
        }
        o.queue.pop_front()
    }
}

/// What the player reads when the host refuses them, from the host's reason ([`rl_net::net::Identity::refusal`]).
fn refusal_toast(reason: &str) -> &'static str {
    if reason.contains("rules profile") {
        "O anfitrião recusou: as regras (F10) são diferentes"
    } else {
        "O anfitrião recusou: versão ou arquivos do jogo diferentes"
    }
}

/// What the player reads when the way over the relay fails (P6-50).
fn relay_toast(why: Why) -> &'static str {
    match why {
        Why::NoRoom => "Nenhuma partida com este código",
        Why::RoomFull => "Esta partida já está completa",
        Why::ServerFull => "O servidor de partidas está cheio - tente mais tarde",
        Why::TooMany => "Tentativas demais - espere um minuto",
        Why::Version => "O servidor de partidas é de outra versão do jogo",
        Why::Silent => "O servidor de partidas não respondeu",
    }
}

#[cfg(test)]
#[path = "dplay_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::Table;
    use rl_mem::Flat;
    use std::rc::Rc;

    /// A network that answers from its fields and notes the calls made of it.
    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<FakeState>>);

    #[derive(Default)]
    struct FakeState {
        sessions: Vec<SessionInfo>,
        session: SessionInfo,
        players: Vec<(u32, String, bool)>,
        events: VecDeque<Event>,
        public: Option<String>,
        trouble: Option<Why>,
        /// Whether `host`, `join` and `create_player` work.
        up: bool,
        calls: Vec<String>,
    }

    impl Fake {
        fn note(&self, call: String) -> Result<(), String> {
            let mut s = self.0.borrow_mut();
            s.calls.push(call);
            if s.up { Ok(()) } else { Err("down".into()) }
        }
    }

    impl Network for Fake {
        fn start_discovery(&self) {
            let _ = self.note("discover".into());
        }
        fn sessions(&self) -> Vec<SessionInfo> {
            self.0.borrow().sessions.clone()
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            self.0.borrow().players.clone()
        }
        fn host(&self, s: SessionInfo) -> Result<(), String> {
            self.note(format!("host {} {}", s.name, s.max_players))
        }
        fn join(&self, s: &SessionInfo) -> Result<(), String> {
            self.note(format!("join {}", s.name))
        }
        fn session(&self) -> SessionInfo {
            self.0.borrow().session.clone()
        }
        fn create_player(&self, name: &str) -> Result<u32, String> {
            self.note(format!("player {name}")).map(|()| 7)
        }
        fn destroy_player(&self, id: u32) {
            let _ = self.note(format!("destroy {id}"));
        }
        fn send(&self, from: u32, to: u32, data: &[u8]) {
            let _ = self.note(format!("send {from} {to} {data:?}"));
        }
        fn close(&self) {
            let _ = self.note("close".into());
        }
        fn next_event(&self) -> Option<Event> {
            self.0.borrow_mut().events.pop_front()
        }
        fn local_address(&self) -> Option<String> {
            Some("10.0.0.1".into())
        }
        fn public_address(&self) -> Option<String> {
            self.0.borrow().public.clone()
        }
        fn relay_trouble(&self) -> Option<Why> {
            self.0.borrow_mut().trouble.take()
        }
    }

    #[derive(Default)]
    struct Player {
        toasts: Vec<String>,
        asked: u32,
    }

    impl Ui for Player {
        fn toast(&mut self, text: String) {
            self.toasts.push(text);
        }
        fn ask_host_address(&mut self) {
            self.asked += 1;
        }
    }

    struct Rig {
        net: Fake,
        objects: Objects,
        table: Table,
        mem: Flat,
        heap: Heap,
        player: Player,
    }

    impl Rig {
        fn new() -> Rig {
            let net = Fake::default();
            net.0.borrow_mut().up = true;
            let mut table = Table::default();
            table.next_stub = rl_mem::IMAGE_BASE;
            Rig {
                objects: Objects::new(net.clone()),
                net,
                table,
                mem: Flat::new(),
                heap: Heap::default(),
                player: Player::default(),
            }
        }

        /// The service, and the heap.
        fn dp(&mut self) -> (Host<'_, &mut Flat>, &mut Heap) {
            let guest = Guest::new(&mut self.table, &mut self.mem);
            (Host { objects: &mut self.objects, guest, ui: &mut self.player }, &mut self.heap)
        }

        fn take_calls(&self) -> Vec<String> {
            std::mem::take(&mut self.net.0.borrow_mut().calls)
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

    fn names(l: Vec<SessionInfo>) -> Vec<String> {
        l.into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn one_tcpip_provider() {
        let mut r = Rig::new();
        let p = r.dp().0.providers();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].guid, p[0].name, p[0].major, p[0].minor), (GUID_TCPIP, "Internet / LAN (TCP/IP)", 6, 0));
    }

    #[test]
    fn the_object_s_interfaces_are_objects_of_their_own() {
        let mut r = Rig::new();
        let (mut dp, heap) = r.dp();
        let (ok, a) = dp.create(heap);
        let (ok2, b) = dp.query_interface(heap, a);
        assert_eq!((ok, ok2), (DP_OK, DP_OK));
        assert_ne!(a, b);
        assert_eq!(dp.release(a), 0);
        let vtable = r.mem.rd32(b);
        assert_eq!(vtable, r.mem.rd32(a), "of one kind");
        // The slots the game calls.
        for (method, slot) in [
            ("Release", 8),
            ("Close", 0x10),
            ("CreatePlayer", 0x18),
            ("DestroyPlayer", 0x24),
            ("EnumPlayers", 0x30),
            ("EnumSessions", 0x34),
            ("GetSessionDesc", 0x58),
            ("Open", 0x60),
            ("Receive", 0x64),
            ("Send", 0x68),
        ] {
            assert_eq!(r.table.method(r.mem.rd32(vtable + slot)), Some(("IDirectPlay", method)));
        }
    }

    #[test]
    fn no_sessions_asks_for_a_host_once() {
        let mut r = Rig::new();
        assert!(r.dp().0.enum_sessions(0, [0; 16]).is_empty());
        assert_eq!((r.take_calls(), r.player.asked), (vec!["discover".to_string()], 1));
        r.dp().0.enum_sessions(0, [0; 16]);
        assert_eq!(r.player.asked, 1, "not asked twice for the same screen");
        assert_eq!(r.dp().0.close(0), DP_OK);
        r.dp().0.enum_sessions(0, [0; 16]);
        assert_eq!(r.player.asked, 2, "asked again once the session is closed");
    }

    #[test]
    fn sessions_are_filtered_by_application() {
        let mut r = Rig::new();
        r.objects.asked_host = true;
        r.net.0.borrow_mut().sessions = vec![session(1, 7, &[]), session(2, 8, &[])];
        assert_eq!(names(r.dp().0.enum_sessions(0, [0; 16])), ["s1", "s2"]);
        assert!(!r.objects.asked_host, "finding a session clears the flag");
        assert_eq!(names(r.dp().0.enum_sessions(0, [8; 16])), ["s2"]);
        assert_eq!(r.player.asked, 0);
        assert!(r.dp().0.enum_sessions(0, [9; 16]).is_empty());
        assert_eq!(r.player.asked, 1, "other applications' sessions do not count");
    }

    #[test]
    fn players_of_our_session_and_of_a_discovered_one() {
        let mut r = Rig::new();
        let net = r.net.clone();
        net.0.borrow_mut().sessions = vec![session(1, 7, &[]), session(3, 7, &[(5, "bob"), (6, "eve")])];
        let mut dp = r.dp().0;
        assert!(dp.enum_players(0, None).is_empty());
        assert!(dp.enum_players(0, Some(&[1; 16])).is_empty());
        assert_eq!(dp.enum_players(0, Some(&[3; 16])), [(5, "bob".to_string()), (6, "eve".to_string())]);
        assert!(dp.enum_players(0, Some(&[4; 16])).is_empty(), "unknown session");
        net.0.borrow_mut().players = vec![(1, "alice".into(), true), (2, "carol".into(), false)];
        assert_eq!(dp.enum_players(0, None), [(1, "alice".to_string()), (2, "carol".to_string())]);
    }

    #[test]
    fn opening_hosts_or_joins() {
        let mut r = Rig::new();
        r.net.0.borrow_mut().sessions = vec![session(1, 7, &[])];
        let mut dp = r.dp().0;
        assert_eq!(dp.open(0, session(9, 7, &[]), OPEN_CREATE), DP_OK);
        assert_eq!(dp.open(0, SessionInfo { max_players: 4, ..session(9, 7, &[]) }, 0), DP_OK);
        assert_eq!(dp.open(0, session(1, 0, &[]), 1), DP_OK);
        assert_eq!(dp.open(0, session(2, 0, &[]), 1), DPERR_GENERIC, "nobody advertises it");
        assert_eq!(r.take_calls(), ["host s9 2", "host s9 4", "join s1"]);
        assert_eq!(r.player.toasts, ["Sessão criada - outros jogadores entram com: 10.0.0.1"; 2]);
        r.net.0.borrow_mut().up = false;
        let mut dp = r.dp().0;
        assert_eq!(dp.open(0, session(9, 7, &[]), OPEN_CREATE), DPERR_GENERIC);
        assert_eq!(dp.open(0, session(1, 7, &[]), 1), DPERR_GENERIC);
    }

    #[test]
    fn players_come_and_go() {
        let mut r = Rig::new();
        let mut dp = r.dp().0;
        assert_eq!(dp.create_player(0, "ann"), (DP_OK, 7));
        assert_eq!(dp.send(0, 7, 0, 1, &[1, 2]), DP_OK);
        assert_eq!(dp.destroy_player(0, 7), DP_OK);
        assert_eq!(r.take_calls(), ["player ann", "send 7 0 [1, 2]", "destroy 7"]);
        r.net.0.borrow_mut().up = false;
        assert_eq!(r.dp().0.create_player(0, "ann"), (DPERR_GENERIC, 0));
    }

    #[test]
    fn the_session_description_says_how_much_room_it_needs() {
        let mut r = Rig::new();
        r.net.0.borrow_mut().session = session(5, 7, &[(1, "a")]);
        let mut dp = r.dp().0;
        assert_eq!(dp.get_session_desc(0, 0x1000, 82), (DPERR_BUFFERTOOSMALL, 83, vec![]));
        let (result, need, b) = dp.get_session_desc(0, 0x1000, 83);
        assert_eq!((result, need, b.len()), (DP_OK, 83, 83));
        assert_eq!(
            (&b[8..24], &b[44..52], &b[80..]),
            (&[5u8; 16][..], &[1, 0, 0, 0, 0x50, 0x10, 0, 0][..], &b"s5\0"[..])
        );
    }

    #[test]
    fn what_arrives_is_received_in_order() {
        let mut r = Rig::new();
        r.net.0.borrow_mut().players = vec![(1, "ann".into(), true), (5, "bob".into(), false)];
        r.net.0.borrow_mut().events = VecDeque::from([
            Event::PlayerAdd { id: 5, name: "bob".into() },
            Event::Data { from: 5, to: 6, data: b"payload".to_vec() },
            Event::Sync { from: 0, data: b"sync".to_vec() },
            Event::Chat { from: 5, text: b"hi".to_vec() },
            Event::PlayerDel { id: 5 },
            Event::SessionLost,
        ]);
        r.objects.queue.push_back(Message::now_host());
        let mut dp = r.dp().0;
        assert_eq!(dp.message_count(), 5);
        let mut recv = |flags, size| dp.receive(0, flags, 0x2000, size);
        let m = recv(0, 256).message.unwrap();
        assert_eq!((m.from, m.data), (0, [&SYS_HOST.to_le_bytes()[..], &[0; 4]].concat()));
        // Buffer too small: the needed size is reported and the message stays queued.
        let small = Received { result: DPERR_BUFFERTOOSMALL, size: Some(52), message: None };
        assert_eq!(recv(0, 51), small);
        // A player joined, peeked first, then consumed.
        let peeked = recv(RECEIVE_PEEK, 52);
        assert_eq!((peeked.result, peeked.size), (DP_OK, Some(52)));
        let m = recv(0, 256);
        assert_eq!(m, peeked);
        let m = m.message.unwrap();
        let word = |at: usize| u32::from_le_bytes(m.data[at..at + 4].try_into().unwrap());
        assert_eq!((m.from, m.to, word(0), word(4), word(8), word(12)), (0, 0, 3, 1, 5, 2));
        assert_eq!((word(32), word(36), &m.data[48..]), (0x2030, 0x2030, &b"bob\0"[..]), "the name is pointed at");
        // A player's message keeps its sender and recipient.
        let m = recv(0, 256).message.unwrap();
        assert_eq!(m, Message { from: 5, to: 6, data: b"payload".to_vec() });
        // A player left, then the session is lost.
        let m = recv(0, 256).message.unwrap();
        assert_eq!((m.data.len(), m.data[0], m.data[8]), (44, 5, 5));
        let m = recv(0, 256).message.unwrap();
        assert_eq!((m.data.len(), m.data[0]), (8, 0x31));
        assert_eq!(recv(0, 256), Received { result: DPERR_NOMESSAGES, size: None, message: None });
        drop(dp);
        // The sync channel's frame is kept apart, never received by the game.
        assert_eq!(r.objects.sync, [(0, b"sync".to_vec())]);
        // So is what a player writes.
        assert_eq!(r.objects.chat, [(5, b"hi".to_vec())]);
    }

    #[test]
    fn a_run_that_never_reads_the_chat_keeps_the_last_of_it() {
        let mut r = Rig::new();
        r.net.0.borrow_mut().events = (0..100).map(|i| Event::Chat { from: 5, text: vec![i] }).collect();
        r.objects.pump();
        let kept: Vec<u8> = r.objects.chat.iter().map(|(_, t)| t[0]).collect();
        assert_eq!(kept, (100 - CHAT_WAITING as u8..100).collect::<Vec<_>>());
        assert_eq!(r.dp().0.message_count(), 0);
    }

    #[test]
    fn the_public_address_is_announced_once() {
        let mut r = Rig::new();
        r.net.0.borrow_mut().public = Some("1.2.3.4:5".into());
        let mut dp = r.dp().0;
        dp.receive(0, 0, 0, 0);
        dp.receive(0, 0, 0, 0);
        assert_eq!(r.player.toasts, ["Endereço público: 1.2.3.4:5"]);
    }

    /// P6-50: a joiner reads why its code led nowhere and is asked again, a host reads why it has none.
    #[test]
    fn trouble_with_the_relay_is_told() {
        let mut r = Rig::new();
        r.dp().0.enum_sessions(0, [0; 16]);
        r.dp().0.enum_sessions(0, [0; 16]);
        assert_eq!((r.player.asked, r.player.toasts.len()), (1, 0));
        r.net.0.borrow_mut().trouble = Some(Why::NoRoom);
        r.dp().0.enum_sessions(0, [0; 16]);
        r.dp().0.enum_sessions(0, [0; 16]);
        assert_eq!(r.player.asked, 2);
        r.net.0.borrow_mut().trouble = Some(Why::Silent);
        r.dp().0.receive(0, 0, 0, 0);
        assert_eq!(r.player.toasts, ["Nenhuma partida com este código", "O servidor de partidas não respondeu"]);
        let all = [Why::NoRoom, Why::RoomFull, Why::ServerFull, Why::TooMany, Why::Version, Why::Silent];
        let mut texts = all.map(relay_toast).to_vec();
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), all.len());
    }

    #[test]
    fn offline_a_session_is_this_machine_s_alone() {
        let mut r = Rig::new();
        r.objects = Objects::default();
        let mut dp = r.dp().0;
        assert!(dp.enum_sessions(0, [0; 16]).is_empty());
        assert_eq!(dp.create_player(0, "ann").0, DPERR_GENERIC, "no session");
        assert_eq!(dp.open(0, session(1, 7, &[]), 1), DPERR_GENERIC);
        assert_eq!(dp.open(0, SessionInfo { guid: [0; 16], ..session(0, 7, &[]) }, OPEN_CREATE), DP_OK);
        assert_eq!((dp.create_player(0, "ann"), dp.create_player(0, "bob")), ((DP_OK, 1), (DP_OK, 2)));
        assert_eq!(dp.destroy_player(0, 1), DP_OK);
        assert_eq!(dp.enum_players(0, None), [(2, "bob".to_string())]);
        let (_, _, b) = dp.get_session_desc(0, 0, 0xd4);
        assert_eq!((&b[8..24], b[44]), (&b"offline session!"[..], 1));
        dp.send(0, 2, 0, 1, b"x");
        assert_eq!(dp.receive(0, 0, 0, 0x100).result, DPERR_NOMESSAGES);
        assert!(dp.enum_sessions(0, [0; 16]).is_empty(), "our own");
        dp.close(0);
        assert!(dp.enum_players(0, None).is_empty());
        // Closed, it is listed and can be joined.
        let listed = dp.enum_sessions(0, [7; 16]);
        let (ann, bob) = ((1, "ann".to_string()), (2, "bob".to_string()));
        assert_eq!((listed.len(), &listed[0].players), (1, &vec![ann.clone(), bob.clone()]));
        assert_eq!(dp.open(0, listed[0].clone(), 1), DP_OK);
        assert_eq!(dp.create_player(0, "eve"), (DP_OK, 3));
        assert_eq!(dp.enum_players(0, None), [ann, bob, (3, "eve".to_string())]);
        // A default network has no session either.
        struct Bare;
        impl Network for Bare {
            fn sessions(&self) -> Vec<SessionInfo> {
                vec![session(1, 7, &[])]
            }
            fn players(&self) -> Vec<(u32, String, bool)> {
                vec![]
            }
        }
        r.objects = Objects::new(Bare);
        let mut dp = Host { objects: &mut r.objects, guest: Guest::new(&mut r.table, &mut r.mem), ui: &mut () };
        assert_eq!(dp.open(0, session(1, 7, &[]), 0), DPERR_GENERIC);
        assert_eq!(dp.open(0, session(1, 7, &[]), 1), DPERR_GENERIC);
        assert!(dp.enum_sessions(0, [9; 16]).is_empty());
        assert_eq!(dp.create_player(0, "x").0, DPERR_GENERIC);
        dp.destroy_player(0, 1);
        dp.close(0);
        assert_eq!((dp.get_session_desc(0, 0, 100).1, dp.receive(0, 0, 0, 0).result), (81, DPERR_NOMESSAGES));
    }
}
