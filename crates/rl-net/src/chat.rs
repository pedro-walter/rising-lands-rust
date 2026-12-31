//! What the players of a network game write to each other (P6-84): the limits both ends keep to. The text is one byte
//! a letter, in the code page of the game's fonts (1252); what the bytes may be is for whoever shows them to say.

use std::time::{Duration, Instant};

/// The most letters of a message. A longer one is not sent, and not passed on.
pub const LETTERS: usize = 60;

/// How many messages may come at once, and how often one more: what a player may send.
pub const SENDER: (u32, Duration) = (4, Duration::from_secs(2));
/// The same for who receives them. More at once, for those of a slow line come together: the messages of an honest
/// sender pass even when it stood still for eight seconds.
pub const RECEIVER: (u32, Duration) = (8, Duration::from_secs(2));

/// How many messages one player has left.
#[derive(Clone, Copy, Debug)]
pub struct Rate {
    most: u32,
    every: Duration,
    left: u32,
    /// When the last one was given back.
    since: Instant,
}

impl Rate {
    pub fn new((most, every): (u32, Duration), now: Instant) -> Rate {
        Rate { most, every, left: most, since: now }
    }

    /// Whether one more may pass now; it is counted if so.
    pub fn take(&mut self, now: Instant) -> bool {
        while self.left < self.most && now.saturating_duration_since(self.since) >= self.every {
            self.left += 1;
            self.since += self.every;
        }
        if self.left == self.most {
            self.since = now;
        }
        let one = self.left > 0;
        self.left -= u32::from(one);
        one
    }
}

/// Whether `text` has a length that a message may have.
pub fn fits(text: &[u8]) -> bool {
    (1..=LETTERS).contains(&text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_may_send_some_at_once_and_then_one_from_time_to_time() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut r = Rate::new((3, Duration::from_secs(2)), t0);
        assert_eq!([0, 0, 1, 1, 2].map(|ms| r.take(at(ms))), [true, true, true, false, false]);
        assert!(!r.take(at(1999)));
        assert!(r.take(at(2001)) && !r.take(at(2002)), "one more after two seconds");
        assert!(r.take(at(4000)), "asking in vain costs nothing");
        // After a long rest as many as at first, not more.
        assert_eq!([0, 1, 2, 3].map(|ms| r.take(at(100_000 + ms))), [true, true, true, false]);
        // A clock that goes back gives nothing.
        assert!(!r.take(t0));
    }

    #[test]
    fn what_an_honest_player_sent_passes_after_a_standstill() {
        let t0 = Instant::now();
        let (mut out, mut inn) = (Rate::new(SENDER, t0), Rate::new(RECEIVER, t0));
        // Somebody who tries ten times a second for eight seconds, all of it received at the end of them.
        let sent = (0..80).filter(|i| out.take(t0 + Duration::from_millis(i * 100))).count();
        assert_eq!(sent, 4 + 3);
        let end = t0 + Duration::from_secs(8);
        assert!((0..sent).all(|_| inn.take(end)));
        // Without a rate of its own a sender gets no more than ours through.
        assert_eq!((0..1000).filter(|_| inn.take(end)).count(), 1);
    }

    #[test]
    fn a_message_has_some_letters_and_not_too_many() {
        assert!(!fits(b"") && fits(b"a") && fits(&[b'a'; LETTERS]) && !fits(&[b'a'; LETTERS + 1]));
    }
}
