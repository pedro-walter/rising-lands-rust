//! A network of the tests: no sockets. What arrives, which calls work and what is listed are set by
//! the test; what is sent and joined is kept.

use rl_host::dplay::{Event, Network, Objects, SessionInfo};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Default)]
pub struct State {
    pub sessions: Vec<SessionInfo>,
    /// Whether `host`, `join` and `create_player` work.
    pub host: bool,
    pub join: bool,
    pub player: bool,
    /// What arrives, one look at the network for each entry up to a `None`.
    pub events: VecDeque<Option<Event>>,
    /// (to, data)
    pub sent: Vec<(u32, Vec<u8>)>,
    pub joined: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Fake(pub Rc<RefCell<State>>);

impl Fake {
    pub fn objects(&self) -> Objects {
        Objects::new(self.clone())
    }
}

fn answer(works: bool) -> Result<(), String> {
    if works { Ok(()) } else { Err("down".into()) }
}

impl Network for Fake {
    fn sessions(&self) -> Vec<SessionInfo> {
        self.0.borrow().sessions.clone()
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        vec![]
    }
    fn host(&self, _session: SessionInfo) -> Result<(), String> {
        answer(self.0.borrow().host)
    }
    fn join(&self, session: &SessionInfo) -> Result<(), String> {
        self.0.borrow_mut().joined.push(session.name.clone());
        answer(self.0.borrow().join)
    }
    fn create_player(&self, _name: &str) -> Result<u32, String> {
        answer(self.0.borrow().player).map(|()| 7)
    }
    fn send(&self, _from: u32, to: u32, data: &[u8]) {
        self.0.borrow_mut().sent.push((to, data.to_vec()));
    }
    fn next_event(&self) -> Option<Event> {
        self.0.borrow_mut().events.pop_front().flatten()
    }
}
