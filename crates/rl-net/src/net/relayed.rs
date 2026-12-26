//! The way through a relay server (P6-50): [`Net`] as a host with a code, and as a joiner that has one.
//!
//! The relay only joins connections ([`crate::relay`]), so a joiner's is the star's own connection to the
//! host. Two frame kinds are on such connections only: [`INFO`], before `HELLO`, asks for the session
//! (what UDP discovery does directly), and [`KEEP_ALIVE`] is sent every few seconds, so that silence
//! means that the other side is gone, for the relay and for us.

use super::*;
use crate::relay::{self, ANSWER, Answer, Code, PING, Request, Why};

/// A joiner's question for the session; the host answers `SESSION`. As many as it likes, before `HELLO`.
pub(super) const INFO: u8 = 11;
/// Nothing: the readers skip it.
pub(super) const KEEP_ALIVE: u8 = 12;

const KEEP_ALIVE_EVERY: Duration = Duration::from_secs(5);
/// A relayed connection this long without a byte is gone (the relay itself gives up earlier).
pub(super) const SILENCE: Duration = Duration::from_secs(45);
/// How often a joiner asks for the session, and how long it waits for an answer.
const ASK_EVERY: Duration = Duration::from_secs(1);
const ASK_WAIT: Duration = Duration::from_secs(5);
/// The joiner's connection closes when the game has not asked for sessions for so long.
const ASK_IDLE: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(10);
/// How long after a failure a host asks for a room again.
const AGAIN: Duration = Duration::from_secs(10);
/// How often the threads here look whether they are still wanted.
const LOOK: Duration = Duration::from_millis(200);

/// What [`Core`] keeps for the relay.
#[derive(Default)]
pub(super) struct Relay {
    /// The relay's address; `None`: only the direct ways.
    address: Option<String>,
    /// Our room's code, while we host one.
    code: Option<Code>,
    /// The host's first connection to the relay.
    control: Option<TcpStream>,
    browse: Option<Arc<Browse>>,
    /// Goes up whenever a session begins or ends: threads of an older one stop.
    pub(super) epoch: u64,
    /// The connection to our host is over the relay.
    pub(super) joined: bool,
    /// When the game last asked for sessions.
    asked: Option<Instant>,
    trouble: Option<Why>,
}

/// A joiner's code and, while the session is listed, the connection it will join over.
struct Browse {
    code: Code,
    line: Mutex<Line>,
}

enum Line {
    None,
    Open(TcpStream),
    /// [`Net::join`] has it.
    Taken,
}

impl Relay {
    /// A session begins or ends: what was open is closed, and its threads stop.
    pub(super) fn reset(&mut self) {
        self.epoch += 1;
        self.code = None;
        self.joined = false;
        self.browse = None;
        if let Some(s) = self.control.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Net {
    /// Sets the relay's address (`host` or `host:port`), or none. `RL_RELAY`, when set, wins.
    pub fn set_relay(&self, address: Option<String>) {
        if std::env::var_os("RL_RELAY").is_none() {
            self.use_relay(address);
        }
    }

    pub(super) fn use_relay(&self, address: Option<String>) {
        self.core.lock().unwrap().relay.address = address.map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
    }

    /// Whether a relay is set.
    pub fn has_relay(&self) -> bool {
        self.core.lock().unwrap().relay.address.is_some()
    }

    /// The code of the room we host, once the relay has opened it.
    pub fn relay_code(&self) -> Option<String> {
        self.core.lock().unwrap().relay.code.map(|c| c.to_string())
    }

    /// What went wrong with the relay, once.
    pub fn relay_trouble(&self) -> Option<Why> {
        self.core.lock().unwrap().relay.trouble.take()
    }

    /// The host's side: asks the relay for a room, in the background, for as long as we host.
    pub(super) fn host_relayed(&self) {
        let (epoch, address) = {
            let c = self.core.lock().unwrap();
            (c.relay.epoch, c.relay.address.clone())
        };
        let Some(address) = address else { return };
        let (core, tx, loopback) = (self.core.clone(), self.tx.clone(), self.loopback);
        keep_alive(&core, epoch);
        thread::spawn(move || {
            let mut told = false;
            while current(&core, epoch) {
                let why = room(&core, &tx, epoch, &address, loopback);
                if !current(&core, epoch) {
                    return;
                }
                eprintln!("[net] relay: no room ({why:?})");
                let mut c = core.lock().unwrap();
                c.relay.code = None;
                if !std::mem::replace(&mut told, true) {
                    c.relay.trouble = Some(why);
                }
                drop(c);
                let t0 = Instant::now();
                while t0.elapsed() < AGAIN && current(&core, epoch) {
                    thread::sleep(LOOK);
                }
            }
        });
    }

    /// Takes `text` as a code, if a relay is set and it looks like one: its session is looked for from now on.
    pub(super) fn browse_code(&self, text: &str) -> bool {
        let mut c = self.core.lock().unwrap();
        let Some(code) = Code::parse(text).filter(|_| c.relay.address.is_some()) else { return false };
        c.relay.asked = Some(Instant::now());
        if c.relay.browse.as_ref().is_some_and(|b| b.code == code) {
            return true;
        }
        let browse = Arc::new(Browse { code, line: Mutex::new(Line::None) });
        c.relay.browse = Some(browse.clone());
        drop(c);
        let (core, loopback) = (self.core.clone(), self.loopback);
        thread::spawn(move || look_for_session(&core, &browse, loopback));
        true
    }

    /// Whether `text` is a code here, and not an address.
    pub fn is_code(&self, text: &str) -> bool {
        self.has_relay() && Code::parse(text).is_some()
    }

    /// The game asks for sessions: a joiner's connection stays, and `RL_JOIN` may hold codes.
    pub(super) fn sessions_asked(&self) {
        let codes: Vec<String> = {
            let mut c = self.core.lock().unwrap();
            c.relay.asked = Some(Instant::now());
            if c.relay.address.is_none() {
                return;
            }
            let (codes, hosts) = std::mem::take(&mut c.extra_hosts).into_iter().partition(|h| Code::parse(h).is_some());
            c.extra_hosts = hosts;
            codes
        };
        for code in codes {
            self.browse_code(&code);
        }
    }

    /// Joins the session that the joiner's code led to, over the connection that is there. If that was lost
    /// just now, over a new one.
    pub(super) fn join_by_code(&self, info: &SessionInfo) -> Result<(), String> {
        let browse = self.core.lock().unwrap().relay.browse.take().ok_or("session has no address")?;
        // Not while an answer is awaited: the lock is free only between question and answer.
        let line = std::mem::replace(&mut *browse.line.lock().unwrap(), Line::Taken);
        let mut joined = match line {
            Line::Open(s) => self.join_over(s, info, true),
            _ => Err("no line to the host".into()),
        };
        if joined.as_ref().is_err_and(|e| !e.starts_with(REFUSED)) {
            let address = self.core.lock().unwrap().relay.address.clone().unwrap_or_default();
            joined = match relay::dial(&address, Request::Join(browse.code), self.loopback) {
                Ok((s, Answer::Ready)) => self.join_over(s, info, true),
                other => Err(format!("the relay: {:?}", other.err())),
            };
        }
        if joined.is_err() {
            // Listed again, or the player learns why not.
            self.browse_code(&browse.code.to_string());
        }
        joined
    }

    /// We have joined over the relay.
    pub(super) fn joined_relayed(&self, stream: &TcpStream) {
        let _ = stream.set_read_timeout(Some(SILENCE));
        let epoch = {
            let mut c = self.core.lock().unwrap();
            c.relay.joined = true;
            c.relay.epoch
        };
        keep_alive(&self.core, epoch);
    }
}

fn current(core: &Mutex<Core>, epoch: u64) -> bool {
    core.lock().unwrap().relay.epoch == epoch
}

/// Sends [`KEEP_ALIVE`] on every relayed connection of the session `epoch`, until it ends.
fn keep_alive(core: &Arc<Mutex<Core>>, epoch: u64) {
    let core = core.clone();
    thread::spawn(move || {
        let mut last = Instant::now();
        loop {
            thread::sleep(LOOK);
            let mut c = core.lock().unwrap();
            if c.relay.epoch != epoch {
                return;
            }
            if last.elapsed() < KEEP_ALIVE_EVERY {
                continue;
            }
            last = Instant::now();
            for cn in c.conns.values_mut().filter(|cn| cn.relayed) {
                write_frame(&mut cn.stream, &[KEEP_ALIVE]);
            }
            if c.relay.joined
                && let Some(s) = c.host_stream.as_mut()
            {
                write_frame(s, &[KEEP_ALIVE]);
            }
        }
    });
}

/// Hosts one room until it is lost, and says why.
fn room(core: &Arc<Mutex<Core>>, tx: &Sender<Event>, epoch: u64, address: &str, loopback: bool) -> Why {
    let (mut s, code) = match relay::dial(address, Request::Host, loopback) {
        Ok((s, Answer::Room(code))) => (s, code),
        Ok(_) => return Why::Silent,
        Err(why) => return why,
    };
    let Ok(clone) = s.try_clone() else { return Why::Silent };
    {
        let mut c = core.lock().unwrap();
        if c.relay.epoch != epoch {
            return Why::Silent;
        }
        c.relay.code = Some(code);
        c.relay.control = Some(clone);
    }
    eprintln!("[net] relay: the code is {code}");
    let _ = s.set_read_timeout(Some(LOOK));
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    let mut buf = [0u8; ANSWER];
    let mut have = 0;
    while current(core, epoch) && heard.elapsed() < SILENCE {
        if pinged.elapsed() >= PING_EVERY {
            pinged = Instant::now();
            if s.write_all(&[PING]).is_err() {
                break;
            }
        }
        match s.read(&mut buf[have..]) {
            Ok(0) => break,
            Ok(n) => have += n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        if have < ANSWER {
            continue;
        }
        (have, heard) = (0, Instant::now());
        match Answer::decode(&buf) {
            Some(Answer::Peer(token)) => {
                let (core, tx, address) = (core.clone(), tx.clone(), address.to_string());
                thread::spawn(move || {
                    if let Ok((s, Answer::Ready)) = relay::dial(&address, Request::Take(token), loopback)
                        && current(&core, epoch)
                    {
                        let _ = s.set_read_timeout(Some(SILENCE));
                        serve_client(s, core, tx, true);
                    }
                });
            }
            Some(Answer::Pong) => {}
            _ => break,
        }
    }
    Why::Silent
}

/// Keeps the session of a joiner's code in the list, over the connection that will join it.
fn look_for_session(core: &Mutex<Core>, browse: &Arc<Browse>, loopback: bool) {
    let mut failed = 0;
    loop {
        let (address, wanted) = {
            let c = core.lock().unwrap();
            if !c.relay.browse.as_ref().is_some_and(|b| Arc::ptr_eq(b, browse)) {
                return;
            }
            (c.relay.address.clone().unwrap_or_default(), c.relay.asked.is_some_and(|t| t.elapsed() < ASK_IDLE))
        };
        let mut line = browse.line.lock().unwrap();
        if matches!(*line, Line::Taken) {
            return;
        }
        if !wanted {
            *line = Line::None;
            drop(line);
            thread::sleep(LOOK);
            continue;
        }
        let asked = ask(&mut line, &address, browse.code, loopback);
        if asked.is_err() {
            *line = Line::None;
        }
        drop(line);
        match asked {
            Ok(mut session) => {
                failed = 0;
                session.addr = None;
                let mut c = core.lock().unwrap();
                // Found on the LAN too: the direct way is the shorter one.
                let direct = |(s, t): &(SessionInfo, Instant)| s.addr.is_some() && t.elapsed() < Duration::from_secs(4);
                if !c.sessions.get(&session.guid).is_some_and(direct) {
                    c.sessions.insert(session.guid, (session, Instant::now()));
                }
            }
            // One lost connection may be bad luck; the relay's word is not.
            Err(Why::Silent) if failed == 0 => {
                eprintln!("[net] relay: the line to the host was lost, once more");
                failed = 1;
            }
            Err(why) => {
                eprintln!("[net] relay: no session ({why:?})");
                let mut c = core.lock().unwrap();
                if c.relay.browse.as_ref().is_some_and(|b| Arc::ptr_eq(b, browse)) {
                    c.relay.browse = None;
                    c.relay.trouble = Some(why);
                }
                return;
            }
        }
        thread::sleep(ASK_EVERY);
    }
}

/// Asks the host for its session, over a new connection if there is none.
fn ask(line: &mut Line, address: &str, code: Code, loopback: bool) -> Result<SessionInfo, Why> {
    if !matches!(line, Line::Open(_)) {
        match relay::dial(address, Request::Join(code), loopback)? {
            (s, Answer::Ready) => *line = Line::Open(s),
            _ => return Err(Why::Silent),
        }
    }
    let Line::Open(s) = line else { return Err(Why::Silent) };
    let _ = s.set_read_timeout(Some(ASK_WAIT));
    if !write_frame(s, &[INFO]) {
        return Err(Why::Silent);
    }
    let answer = read_frame_up_to(s, SMALL_FRAME).ok_or(Why::Silent)?;
    match answer.split_first() {
        Some((&SESSION, body)) => decode_session(body).map(|(s, _)| s).ok_or(Why::Silent),
        _ => Err(Why::Silent),
    }
}
